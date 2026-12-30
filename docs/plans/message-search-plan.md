# Message search: design and plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

Status: approved, in progress. Completed tasks are checked below.

**Goal:** Find a message by its text or file name and open the conversation at that message, in every client.

**Architecture:** PostgreSQL searches folded text through trigram indexes. The timeline read gains two cursors, so a client can open a window anywhere in the history and extend it in both directions. The live history of a channel stays separate from the window opened by a search result.

**Tech stack:** Go 1.27, pgx v5, PostgreSQL 19, React, Kotlin Multiplatform, SwiftUI, GPUI, Ratatui.

**Spec:** the design sections below, [Product](../product.md), and [Contracts](../contracts.md).

## Scope

- Search message text and file names in the current channel or in all channels.
- A result shows the author, channel, date, and a fragment with the matches marked. Choosing it opens the channel at that message.
- `kanal` and `kanał` give the same results, and both find `kanału`. Letter case does not matter.
- Several words can appear in any order. All of them must be in the text, or all of them in one file name.
- Newest results come first, 25 at a time.
- Everyone who can read the server can search all of it, including archived channels and messages from before they joined.
- Deleted and expired messages and deleted channels do not appear.

Not included: author and date filters, search inside files, typo tolerance, word forms that do not contain the typed text (`pies` does not find `psa`), ranking, saved searches, and search history.

## Approaches

| Choice           | Selected                                             | Rejected                                                                                                                  |
| ---------------- | ---------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------- |
| Matching         | Fragments with `pg_trgm`                             | PostgreSQL full-text search has no built-in Polish dictionary. A separate search engine adds a service and a second copy. |
| Polish letters   | A fixed `translate` inside an immutable SQL function | `unaccent` depends on a dictionary, so it needs a wrapper that falsely claims to be immutable.                            |
| Request          | `POST` with a JSON body                              | `GET` puts private search text into URLs and access logs.                                                                 |
| Fragment         | Text segments prepared by the server                 | Match offsets mean different things in UTF-8 and UTF-16, and five client code bases would each cut the text.              |
| Opening a result | A read around the message                            | Paging back to an old message may take hundreds of requests.                                                              |
| Window model     | A second, temporary history next to the live one     | Gaps inside one history complicate every existing update path.                                                            |
| Start of search  | Enter or the search button                           | Search while typing sends many requests and changes results under the pointer.                                            |

## Contract

`POST /api/v1/messages/search` requires an admitted participant.

```
SearchRequest { query: string, channelId?: uuid, before?: int64 }
SearchPage    { results: SearchResult[], before: int64 }
SearchResult  { messageId, sequence, channelId, authorId, nickname, createdAt,
                excerpt: Segment[], fileName?: Segment[] }
Segment       { text: string, match: boolean }
```

- `query` has 3 to 100 characters and at most 8 words. At least one word contains three consecutive letters or digits. PostgreSQL would otherwise scan the whole index. Other queries return `400 invalid_request`.
- An unknown or deleted `channelId` returns an empty page, as the timeline does.
- `before` is the sequence of the last result, or 0 when there are no more.
- `excerpt` holds at most 160 characters around the first match, with line breaks as spaces and `…` where text was cut. It is empty for a message without text. `fileName` is present when a file name matched.
- The limit is 60 searches a minute for each participant with a burst of 20. More return `429 try_later`.

`GET /api/v1/channels/{id}/timeline` accepts at most one of `before`, `after`, and `around`. `HistoryPage` gains `after`.

- `around=S` returns up to 25 messages with a sequence below S and up to 25 from S upward. S may be deleted. The neighbours are still returned.
- `after=S` returns up to 50 messages above S.
- In every response, `before` is the oldest returned sequence if older messages exist, otherwise 0. `after` is the newest returned sequence if newer messages exist, otherwise 0. Messages stay in ascending order.

## Window rules

These rules apply to every client. A **window** is the temporary history opened from a result.

1. If the message is already loaded, scroll to it. Otherwise read `around` into a new window. The live history stays in the cache.
2. The window takes `revision` from the `around` page and then reads changes as usual. It applies changes only from `before` through `after`. When `after` is 0 there is no upper limit.
3. Scrolling down reads `after`. If the page returns `after: 0`, set the revision to the lower of the window's and the page's, then read changes. Without this step, a message created between the page snapshot and its event is lost.
4. A window that reaches the end replaces the cached live history of its channel.
5. While `after` is not 0, the client reports nothing as read, and new messages do not enter the window or move it. "Back to newest" shows a dot when a message from another person arrives.
6. "Back to newest", sending a message, and choosing the open channel in the channel list return to the live history. Leaving the channel discards the window.
7. The target message gets a short highlight and the accessibility focus. The highlight does not animate with reduced motion.
8. If the target no longer exists, show the neighbours and "This message is no longer available".

The query and its results stay in memory until sign-out or a server change, so reopening search continues where it was. They are never stored on the device or logged.

## Interface

| Client   | Entry                                              | Results                                                   |
| -------- | -------------------------------------------------- | --------------------------------------------------------- |
| Web      | Icon in the top bar, Ctrl+K or ⌘K                  | Dialog, full screen on narrow layouts                     |
| GPUI     | Icon in the channel header, Ctrl+K                 | Panel over the conversation                               |
| macOS    | Toolbar icon, ⌘F and a "Conversation" menu command | Sheet                                                     |
| iOS      | Toolbar icon                                       | Sheet with the system search field                        |
| Android  | Icon in the top bar                                | Full-screen view. Back returns to the conversation.       |
| Terminal | F3, changeable in the shortcut settings            | Full-screen list. Enter opens a result and Esc closes it. |

The scope control offers "This channel" and "All channels" and starts with all channels. Every client handles these states: before a search, searching, results, no results, failure with a retry, and loading more.

| Key                 | English                                      | Polish                                        |
| ------------------- | -------------------------------------------- | --------------------------------------------- |
| `searchMessages`    | Search messages                              | Szukaj wiadomości                             |
| `searchAllChannels` | All channels                                 | Wszystkie kanały                              |
| `searchThisChannel` | This channel                                 | Ten kanał                                     |
| `searchHint`        | Enter at least 3 letters or digits in a row. | Wpisz co najmniej 3 litery lub cyfry z rzędu. |
| `searchEmpty`       | No messages found                            | Nie znaleziono wiadomości                     |
| `searchMore`        | Show more results                            | Pokaż więcej wyników                          |
| `backToNewest`      | Back to newest                               | Wróć do najnowszych                           |
| `messageMissing`    | This message is no longer available          | Ta wiadomość nie jest już dostępna            |

Clients show `searchHint` for a query under 3 characters and for `400` from the search.

## Global constraints

- Work on `feat/message-search`, one commit for each task after its checks pass. Do not deploy.
- Before Go edits, apply `modern-go-guidelines:use-modern-go`. Before interface edits, apply `frontend-skill`. Check library APIs with Context7.
- Every new text ships in Polish and English.
- Never log the query, in the server or in a client.
- Old clients keep working. `before` and `revision` keep their meaning.

## Review focus

Each line has a test in the named task.

1. `100%` or `a_b` must match literally, not as a wildcard (Task 1).
2. A file name from macOS with decomposed letters, such as `o` + U+0301, must match `ó` and `o` (Task 1).
3. A message sent while the last `after` page is loading must not disappear (Tasks 3 to 7).
4. Reading an old window must not clear the unread state on other devices (Tasks 3 to 7).
5. A second result chosen before the first one loads must win (Tasks 3 to 7).

## Tasks

### Task 1: Search on the server

**Files:** create `server/internal/community/migrations/0007_message_search.sql`, `server/internal/community/search.go`, `search_test.go`, and `server/internal/httpapi/search.go`. Modify `httpapi/community.go` (limit), `httpapi/messages.go` (route), `packages/api/openapi.json`, and `docs/contracts.md`.

Server verification and measurements: [evidence](../evidence/message-search.md).

**Produces:**

```go
type Segment struct { Text string `json:"text"`; Match bool `json:"match"` }
func (s *Store) SearchMessages(ctx context.Context, query, channel string, before int64) (SearchPage, error)
var ErrInvalidQuery error // mapped to 400 invalid_request
```

- [x] Check assumptions on the pinned `postgres:19.0-alpine` image as the non-superuser `yapper_app`: `pg_trgm` installs, and trigrams include Polish letters. Stop and revise this plan if either fails.
- [x] Write the migration:

```sql
CREATE EXTENSION IF NOT EXISTS pg_trgm SCHEMA public;
CREATE FUNCTION search_text(value text) RETURNS text
  LANGUAGE sql IMMUTABLE STRICT PARALLEL SAFE
  RETURN lower(translate(normalize(value, NFC), 'ĄĆĘŁŃÓŚŹŻąćęłńóśźż', 'ACELNOSZZacelnoszz'));
CREATE INDEX messages_search ON messages
  USING gin (search_text(body) public.gin_trgm_ops) WHERE body IS NOT NULL;
CREATE INDEX attachments_search ON attachments
  USING gin (search_text(name) public.gin_trgm_ops) WHERE message_id IS NOT NULL;
```

The tests use one schema each, so the extension must live in `public`. The existing migration lock covers its concurrent creation. This migration was later merged into `0001_schema.sql`.

- [x] Write failing store tests:
  - `TestSearchFoldsPolishText`: `kanal`, `KANAŁ`, and `kanał` each find "Nowego kanału"; `glosowy kanal` finds "kanał głosowy".
  - `TestSearchTreatsWildcardsLiterally`: `100%` finds "100% pewne" and not "1000 osób"; `abc_d` does not find "abcxd"; a backslash matches itself.
  - `TestSearchFindsFileNames`: `raport` finds "Raport-ó.pdf" stored decomposed, with `fileName` set and an empty `excerpt`; a message with two matching files appears once; words split between text and file name do not match.
  - `TestSearchHidesRemovedContent`: no result after deletion, after expiry, for a detached upload, or for a deleted channel; an archived channel still gives results; an edit replaces the old text.
  - `TestSearchPages`: 60 matches give 25, 25, and 10 without repeats, although a new match arrives between pages.
  - `TestSearchRejectsQueries`: `ab`, `a b c`, `+++`, 101 characters, and 9 words return `ErrInvalidQuery`.
  - `TestSearchExcerpt`: a match at character 1900 is inside the excerpt; joined segments have at most 160 characters without the added `…`; only the original spelling is shown.
- [x] Run `pnpm test:server`. Expect these tests to fail.
- [x] Implement `SearchMessages`. Build one escaped `LIKE` condition for each word, joined with `AND`, because `LIKE ALL` cannot use the index. Query text and file names separately, each with `ORDER BY sequence DESC LIMIT 26`, then merge. First probe the newest 2,000 live messages at the requested channel and `before` boundary through an ordered index read; if fewer than 26 text matches are found, use the complete GIN text query. Measurements showed that a full GIN scan for a frequent word exceeded 500 ms; the bounded probe avoids that scan without changing results or cursors. The 2,000-row size was compared with 256 rows, including a 5% match rate and matches confined to the older half. Fold each character in Go the same way to mark matches. If Go finds no match, return the start of the text unmarked.
- [x] Add the handler with `POST`, `decode`, and its own `searchLimit`. Test `403 access_denied` without a session, as in the rest of the API, 400, and 429 in `httpapi`.
- [x] Run `pnpm generate:api`, `pnpm check:api`, `pnpm test:server`, and `pnpm check`. Expect all to pass.
- [x] Measure 200,000 messages with a rare word, a frequent word, and no match, in one channel and in all. Each must finish under 500 ms, which is the slow-query limit. Record plans, index size, and migration time.
- [x] Commit `feat(server): search messages and file names`.

### Task 2: Timeline in both directions

**Files:** modify `server/internal/community/messages.go`, `messages_test.go`, `server/internal/httpapi/messages.go`, `packages/api/openapi.json`, and `docs/contracts.md`.

**Produces:**

```go
type HistoryCursor struct { Before, After, Around int64 } // at most one is set
func (s *Store) HistoryPage(ctx context.Context, channel string, cursor HistoryCursor) (HistoryPage, error)
// HistoryPage gains After int64 `json:"after"`
```

- [x] Write failing tests `TestHistoryAround` and `TestHistoryAfter` on 120 messages: a middle target returns 50 messages and both cursors; the first and last targets return 0 on the closed side; a deleted target returns its neighbours; reading `after` repeatedly reaches 0 without gaps or repeats; the newest page has `after` 0. Two cursors in one request return 400.
- [x] Run `pnpm test:server`. Expect these tests to fail.
- [x] Implement the reads in the existing repeatable-read transaction. Update the callers of `HistoryPage`.
- [x] Run `pnpm generate:api`, `pnpm test:server`, and `pnpm check`. Expect all to pass.
- [x] Commit `feat(server): read the timeline around a message`.

### Task 3: Web

**Files:** create `apps/web/src/message-search.tsx`, `apps/web/test/timeline-window.test.ts`, and `apps/web/test/message-search.test.tsx`. Modify `api.ts`, `timeline.ts`, `use-conversation.ts`, `message-history.tsx`, `main.tsx`, the styles, `packages/i18n/src/index.ts`, and `test/e2e/community.spec.ts`.

**Produces:**

```ts
createTimeline(channelId: string, observer: TimelineObserver, around?: number)
// HistoryState gains hasNewer and loadingNewer. Timeline gains loadNewer().
// useConversation gains openMessage(channelId, sequence), backToNewest(), newerArrived.
```

- [x] Write failing window tests: rules 2 and 3 with a message created during the last `after` read; an edit above `after` is ignored; no read report while `hasNewer`; a second `openMessage` cancels the first; `backToNewest` shows the live history; sending returns to it.
- [x] Write failing search tests: Enter sends one request; a late response of an older query is ignored; each state in "Interface" is shown; results remain after closing and opening the dialog.
- [x] Run `pnpm test`. Expect these tests to fail.
- [x] Implement the window, then the dialog. `followLatest` must stay off while `hasNewer`. Messages added below must not move the ones being read.
- [x] Add an E2E case: find a message older than 100 others from a different channel, open it, scroll down to the newest, and send a reply. Repeat with the keyboard only and at 390 px.
- [x] Run `pnpm check` and `pnpm test:e2e`. Expect both to pass. Check both languages.
- [x] Commit `feat(web): search messages`.

### Task 4: GPUI

**Files:** create `apps/desktop-gpui/src/app/search.rs`. Modify `app/chat.rs`, `chat_view.rs`, `view.rs`, `drafts.rs`, `server.rs`, and `copy.rs`.

`Chat` also holds the draft, files, and edit, so it stays in place. Move `messages`, `before`, `revision`, and the list state into a `Window` struct with `after: i64`. `Chat` keeps the live `Window` and an optional opened one.

- [x] Write failing unit tests in `chat.rs` for rules 2, 3, and 5, for a second chosen result, and for a draft and its files that survive opening and closing a window.
- [x] Implement the window, then the panel, with the request running outside the interface thread.
- [ ] Run `scripts/check-rust.sh`. Expect it to pass. Check the panel on Windows and Linux, or record what was not checked.
- [x] Commit `feat(desktop): search messages`.

### Task 5: Android and iOS

**Files:** modify `apps/mobile/shared/src/commonMain/kotlin/yapper/MobileClient.kt`, `Models.kt`, and `Copy.kt`. Create `apps/mobile/android/src/main/java/pl/yapper/mobile/MessageSearch.kt` and `apps/apple/shared/MessageSearch.swift`. Modify `MainActivity.kt`, `MobileModel.kt`, and `apps/apple/shared/Workspace.swift`.

**Produces:** `search(query, channelId)`, `searchMore()`, `openMessage(channelId, sequence)`, `backToNewest()`, and `loadNewer()` on `MobileClient`. `Workspace.swift` and `MessageSearch.swift` use the same names, which Task 6 supplies on macOS. `reconcileMessages` gains `after: Long`.

- [x] Write failing tests in `MobileClientTest` and `MobileContractTest` for the window rules, the second chosen result, and clearing the search on sign-out.
- [x] Implement the shared client, then both interfaces. The Apple `Timeline` view needs the target and must not scroll to `latest` while newer messages exist.
- [ ] Run the shared and Android tests and build both applications. Expect success. Check TalkBack, VoiceOver, the keyboard, and large text on both platforms.
- [x] Commit `feat(mobile): search messages`.

### Task 6: macOS

**Files:** modify `apps/apple/macos/CommunityClient.swift`, `MacApp.swift`, both `.lproj` folders, and `apps/apple/tests/CommunitySmoke.swift`.

**Consumes:** the view and method names from Task 5.

- [x] Extend `CommunitySmoke.swift` with the window rules and the second chosen result. Run it and expect a failure.
- [x] Implement the client methods, the toolbar icon, and the menu command.
- [ ] Run the smoke test and build the application. Expect success. Check ⌘F, keyboard selection, and VoiceOver.
- [x] Commit `feat(macos): search messages`.

### Task 7: Terminal

**Files:** create `apps/terminal/src/search_view.rs`. Modify `api.rs`, `workspace.rs`, `app.rs`, `shortcuts.rs`, and `copy.rs`.

- [x] Write failing tests in `workspace.rs` for the window rules and the second chosen result. In `shortcuts.rs`, test that saved preferences without `search` load with F3, or with the next free key when F3 is taken.
- [x] Implement `Shortcut::Search`, the `after` field of `History`, and the view. Mark matches with bold and underline, not only with color.
- [ ] Run `scripts/check-rust.sh`. Expect it to pass. Check an 80 × 24 terminal.
- [x] Commit `feat(terminal): search messages`.

### Task 8: Operations and evidence

**Files:** create `docs/evidence/message-search.md`. Modify `docs/product.md`, `docs/architecture.md`, `docs/operations.md`, `docs/validation.md`, and `docs/implementation-plan.md`.

- [x] Back up an installation with search data and restore it into empty volumes as described in [Operations](../operations.md). The restore runs `pg_restore` as `yapper_app` with `--exit-on-error`, so the extension must restore without a superuser. Search must work afterwards.
- [x] Update an installation from schema 0006 with existing messages. Old messages must be found.
- [x] Confirm that server, ingress, and slow-query logs do not contain a unique search phrase.
- [x] Run `pnpm check:full`. Record every check with its result and every platform that was not verified.
- [x] Commit `docs: record message search evidence`.

## Order

Tasks 1 and 2 come first. Web follows and proves the contract and the window rules before the native clients copy them. Tasks 4, 5, and 7 are then independent. Task 6 follows Task 5. Task 8 is last.

The largest risk is the window in rules 2 to 5, not the search. If the work must be split, Tasks 1 to 3 form a usable release for Web, and the other clients keep working unchanged.
