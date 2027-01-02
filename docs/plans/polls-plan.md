# Polls: design and plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [x]`) syntax for tracking.

Status: implemented, with platform acceptance open. See the [verification record](../evidence/polls.md).

**Goal:** A participant asks a question with fixed answers in a text channel, and everyone sees the votes and who cast them.

**Architecture:** A poll is a message. Its question is the message body, so history, unread marks, deletion, retention, and search work as they do now. Options and votes have their own tables, and each vote gives the message a new revision, like a reaction does.

**Tech stack:** Go 1.27, pgx v5, PostgreSQL 19, React, Kotlin Multiplatform, SwiftUI, GPUI, Ratatui.

**Spec:** the design sections below, [Product](../product.md), and [Contracts](../contracts.md).

## Scope

Decided by the maintainer:

- A person can choose any number of options, and can change or withdraw each vote.
- Everyone sees the total number of votes and who voted for which option.
- A poll has at most 10 options of at most 80 characters. It has no expiry date.
- Only the author closes a poll. The author, moderators, and the owner can delete it.
- A new poll marks a channel as unread. Votes and closing do not.
- Search finds the question, not the options.

Added in this design:

- The question has 1 to 200 characters. There are at least 2 options, and two options cannot be the same, regardless of letter case.
- The question and the options are single lines. They cannot be edited after sending, because that would change what people voted for.
- Closing is final. A closed poll keeps showing its results.
- An archived channel shows its polls and accepts no votes and no closing.
- The author can vote. Results are visible before voting.
- A poll carries no files. People can react to it like to any message.
- "No expiry date" concerns voting. Message retention still erases an old poll with its votes, like any message.
- The votes of a banned person stay, like their reactions. If the author is banned, the poll stays open until staff delete it.
- The terminal shows polls, votes, and withdraws votes. It does not create or close polls.

Not included: anonymous votes, single-choice polls, closing at a set time, options added by other people, notifications about votes, reopening, and a list of all polls in a channel.

## Approaches

| Choice         | Selected                                | Rejected                                                                                                              |
| -------------- | --------------------------------------- | --------------------------------------------------------------------------------------------------------------------- |
| Poll           | A kind of message                       | A separate object needs its own synchronization, deletion, and screens. Reactions as votes have no options or limits. |
| Question       | The message body                        | A separate column needs changes to search, retention, and every check for a removed message.                          |
| Creation       | `POST /channels/{id}/polls`             | Another optional field in the send request mixes two sets of limits.                                                  |
| Vote request   | One option and the wanted state         | A whole set of choices from one device overwrites a vote cast on another. A toggle reverses when it is repeated.      |
| Voting control | A choice counts at once                 | A separate "Vote" button adds a step and an unsaved state.                                                            |
| Who voted      | Names in the message, as with reactions | A separate request needs another loading and error state in every client.                                             |

## Contract

`POST /api/v1/channels/{id}/polls` with `{requestId, question, options}` returns the stored `Message` and publishes `message.created`. It shares the rate limit of messages. A retry with the same `requestId`, question, and options returns the existing message, also after votes or closing. Any other payload with that `requestId` returns `409 conflict`.

```
Message    { …, poll?: Poll }                       // absent for other messages
Poll       { closedAt?: time, voters: Voter[], options: PollOption[] }
PollOption { text: string, voters: number[] }       // indices into poll.voters, in voting order
Voter      { id: uuid, nickname: string }
```

`POST /channels/{id}/messages/{message}/votes` with `{option, active}` casts or withdraws one vote of the caller. `option` is the index in `poll.options`, from 0.

`POST /channels/{id}/messages/{message}/close` with `{}` closes the poll of the caller. Repeating it succeeds and changes nothing.

Voting returns `200 {"saved":true,"revision":58}` with the current message revision, even on a retry. Closing returns `200 {"saved":true}`. A change gives the message a new `revision` and publishes `messages.changed`. It does not change `bodyRevision`, `editedAt`, or unread state.

| Response               | Cause                                                                                  |
| ---------------------- | -------------------------------------------------------------------------------------- |
| `400 invalid_message`  | A question or options outside the limits, or an edit of a poll                         |
| `400 invalid_request`  | An unknown option, or a vote or closing on a message without a poll                    |
| `403 access_denied`    | Closing the poll of another person                                                     |
| `403 channel_archived` | Creating, voting, or closing in an archived channel                                    |
| `409 poll_closed`      | A vote after closing. This code is new.                                                |
| `410 message_gone`     | The poll was deleted or has expired                                                    |
| `429 try_later`        | More than 60 votes a minute, with a burst of 20. Votes and reactions count separately. |

The totals come from the lists. Votes are the sum of all voters, and people are the distinct voter identifiers.

## Interface

```
Kuba  18:42                                    ⋯
Gdzie na pizzę?
Możesz wybrać kilka odpowiedzi.
┌───────────────────────────────────────────┐
│ ☑ Da Grasso  ███████████████████████    3 │
│   Kuba, Ola, Jan                          │
│ ☐ Pizza Hut  ███████                    1 │
│   Ola                                     │
└───────────────────────────────────────────┘
Głosy: 4 · Osoby: 3            [Pokaż głosy]
```

- An option is a checkbox with its text, a bar, the number of votes, and up to three names, then `+N`. The bar shows the share of voters who chose the option. It is empty when nobody voted.
- "Show votes" lists every voter for each option. It is hidden while there are no votes.
- The own choice has a check mark, not only a color. The accessible label contains the option, the number of votes, and the state.
- A repeated press on an option waits for the answer to the first. The display changes when the server's version arrives.
- A closed poll shows "Poll closed" instead of the hint, and its options are not controls. In an archived channel they are not controls either.
- The author's message menu has "Close poll" with a confirmation, and "Delete message". It has no "Edit message".
- Text wraps, including one word of 80 letters.

The form has a question, two empty options, "Add an option" up to 10, and a remove button while there are more than 2 options. Fully empty options are skipped when sending. "Send poll" is active when the question and at least two different options are filled in. A failure keeps the form and its contents, and sending the same contents again repeats the same `requestId`. Pressing outside the form does not close it. Cancel, Esc, and the system back action discard it. The message draft of the channel stays unchanged. A sent poll returns the view to the newest messages, like a sent message.

| Client   | Entry to the form                                 | Form                             |
| -------- | ------------------------------------------------- | -------------------------------- |
| Web      | Button next to "Add files"                        | Dialog                           |
| GPUI     | Button next to "Add files"                        | Panel over the chat              |
| Android  | Button next to "Add files"                        | Full-screen view                 |
| iOS      | "Create a poll" in the "Add files" menu           | Sheet                            |
| macOS    | Button next to "Add files"                        | Sheet                            |
| Terminal | None. F12 lists the polls of the loaded messages. | Enter casts or withdraws a vote. |

| Key                | English                                                              | Polish                                                                    |
| ------------------ | -------------------------------------------------------------------- | ------------------------------------------------------------------------- |
| `createPoll`       | Create a poll                                                        | Utwórz ankietę                                                            |
| `pollQuestion`     | Question                                                             | Pytanie                                                                   |
| `pollOption`       | Option                                                               | Opcja                                                                     |
| `addPollOption`    | Add an option                                                        | Dodaj opcję                                                               |
| `removePollOption` | Remove option                                                        | Usuń opcję                                                                |
| `pollDuplicate`    | Two options are the same.                                            | Dwie opcje są takie same.                                                 |
| `sendPoll`         | Send poll                                                            | Wyślij ankietę                                                            |
| `pollHint`         | You can choose several answers.                                      | Możesz wybrać kilka odpowiedzi.                                           |
| `pollVotes`        | Votes                                                                | Głosy                                                                     |
| `pollVoters`       | People                                                               | Osoby                                                                     |
| `showVotes`        | Show votes                                                           | Pokaż głosy                                                               |
| `closePoll`        | Close poll                                                           | Zamknij ankietę                                                           |
| `confirmClosePoll` | Nobody will be able to vote or change a vote. This cannot be undone. | Nikt nie będzie mógł zagłosować ani zmienić głosu. Tego nie można cofnąć. |
| `pollClosed`       | Poll closed                                                          | Ankieta zamknięta                                                         |
| `poll_closed`      | This poll is closed.                                                 | Ta ankieta jest zamknięta.                                                |
| `polls`            | Polls                                                                | Ankiety                                                                   |
| `noPolls`          | No polls in the loaded messages                                      | Brak ankiet we wczytanych wiadomościach                                   |

The last two are for the terminal only. Web maps `poll_closed` to the key `pollClosedError`. Rust clients use the same names in snake case.

## Global constraints

- Work on `feat/polls`, one commit for each task after its checks pass. Do not deploy. No attribution to an AI assistant in commits.
- Change `0001_schema.sql` directly. There are no installations, so add no migration and no support for older clients.
- Before Go edits, apply `modern-go-guidelines:use-modern-go`. Before interface edits, apply `frontend-skill`. Check library APIs with Context7.
- Every new text ships in Polish and English, exactly as in the table.
- Never log questions, options, or votes.
- Limits: question 1–200 characters, 2–10 options, option 1–80 characters. Characters are Unicode code points, as in messages.

## Review focus

Each line has a test in the named tasks.

1. A sent poll whose response was lost must not appear twice after a retry, even if someone already voted (Task 1).
2. A vote that waits while the author closes the poll must be refused, not counted after closing (Task 1).
3. A double click must cast one vote, not cast and withdraw it (Tasks 2 to 6).
4. Votes from other people must not mark a read channel as unread (Task 1).
5. An 80-letter word or 10 long options must not break the layout at 390 px or 80 columns (Tasks 2 and 6).

## Tasks

### Task 1: Server and contract

**Files:** create `server/internal/community/polls.go`, `polls_test.go`, `server/internal/httpapi/polls.go`, and `polls_test.go`. Modify `community/migrations/0001_schema.sql`, `community/messages.go`, `community/store.go`, `community/cleanup.go`, `community/search_test.go`, `httpapi/community.go`, `httpapi/messages.go`, `httpapi/operations.go`, `packages/api/openapi.json`, `packages/api/src/index.ts`, `packages/api/event-examples.json`, `scripts/test-containers.ts`, and `docs/contracts.md`.

**Produces:**

```go
type Poll struct { ClosedAt *time.Time `json:"closedAt,omitempty"`; Voters []Voter `json:"voters"`; Options []PollOption `json:"options"` }
type PollOption struct { Text string `json:"text"`; Voters []int `json:"voters"` } // never null
type Voter struct { ID string `json:"id"`; Nickname string `json:"nickname"` }
// Message gains Poll *Poll `json:"poll,omitempty"`.

func (s *Store) SendPoll(ctx context.Context, actor, channel, requestID, question string, options []string) (Message, *CreatedMessage, error)
type PollChange struct { Changed bool; Revision int64 }
func (s *Store) SetVote(ctx context.Context, actor, channel, id string, option int, active bool) (PollChange, error)
func (s *Store) ClosePoll(ctx context.Context, actor, channel, id string) (bool, error)
var ErrPollClosed error // 409 poll_closed
var ErrNoPoll error     // 400 invalid_request
var ErrPollEdit error   // 400 invalid_message
```

- [x] Add the tables after `reactions`:

```sql
-- The question is the body of the message.
CREATE TABLE polls (
 message_id uuid PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
 closed_at timestamptz
);
CREATE TABLE poll_options (
 message_id uuid NOT NULL REFERENCES polls(message_id) ON DELETE CASCADE,
 position smallint NOT NULL CHECK(position BETWEEN 0 AND 9),
 text text NOT NULL,
 PRIMARY KEY(message_id,position)
);
CREATE TABLE poll_votes (
 -- Keeps the order in which people voted.
 sequence bigint GENERATED ALWAYS AS IDENTITY,
 message_id uuid NOT NULL,
 position smallint NOT NULL,
 participant_id uuid NOT NULL REFERENCES participants(id),
 PRIMARY KEY(message_id,position,participant_id),
 FOREIGN KEY(message_id,position) REFERENCES poll_options ON DELETE CASCADE
);
CREATE INDEX poll_votes_participant ON poll_votes(participant_id);
```

- [x] Write failing store tests:
  - `TestPoll`: a new poll has its options in order, empty non-null `voters`, and `CreatedMessage.Poll` set; an ordinary message has `Poll == nil`. One person votes for options 0 and 2, withdraws 0, and only 2 remains. Repeating a vote returns `Changed: false` and keeps the revision. Voters appear in the order of voting. A vote changes `Revision` but not `BodyRevision` or `EditedAt`.
  - `TestPollRetry`: the same request after a vote and after closing returns the same ID and a nil `*CreatedMessage`. Another question, another option, another order, and a plain `Send` with the same request ID and text each return `ErrConflict`. `SendPoll` with the request ID of a plain message also does.
  - `TestClosePoll`: another participant and a moderator get `ErrDenied`; the author succeeds; a repeat returns `false`; a later vote or withdrawal returns `ErrPollClosed`; the votes remain.
  - `TestVoteWaitsForClosing`: a transaction holds the channel lock and closes the poll while `SetVote` waits. After the commit, `SetVote` returns `ErrPollClosed` and `poll_votes` is empty.
  - `TestPollRefusals`: an option past the last one and a plain message return `ErrNoPoll`; an archived channel returns `ErrArchived` for creating, voting, and closing; a deleted poll returns `ErrMessageGone`; `EditMessage` on a poll returns `ErrPollEdit`.
  - `TestPollsEndWithTheirMessage`: deletion by a moderator, retention, and a channel purge each leave no rows in the three tables.
  - `TestPollUnread`: a new poll marks the channel for another person. After `MarkRead`, a vote by a third person and closing leave it unmarked.
  - `TestSearchFindsPollQuestions` in `search_test.go`: `pizz` finds the question "Gdzie na pizzę?", and a word that occurs only in an option finds nothing.
  - A guest who only voted survives `RemoveInactiveGuests`.
- [x] Write failing handler tests in `httpapi/polls_test.go` with `newAttachmentFixture`. These bodies return `400 invalid_message`: an empty question, 201 characters, a line break in the question or in an option, 1 option, 11 options, an empty option, 81 characters, and `["Tak","tak"]`. Exactly 200 characters with 10 options of 80 `ż` succeeds. A missing `active`, option `-1`, and option `10` return `400 invalid_request`. The 21st quick vote returns `429 try_later` while a reaction still succeeds. No session returns `403 access_denied`.
- [x] Run `pnpm test:server`. Expect these tests to fail.
- [x] Implement storage. Move the body of `Send` to an unexported function that also takes the options, so that the 39 existing callers keep their signature. Insert the poll and its options in the transaction that already extends the batch for files. Read the poll through a `messagePoll` column in `messageFields`, like `messageReactions`, with SQL `NULL` when there is none. Compare the kind and the options in the retry check.
- [x] `SetVote` and `ClosePoll` take the channel lock first through `lockMessageChannel`, like `SetReaction`. Add the poll removal to `redactMessages` and the voter check to `RemoveInactiveGuests`.
- [x] Add the three routes, `voteLimit` with 60 a minute and a burst of 20, and the mapping of the new errors. Creation uses `messageLimit`. Reuse `messageResult`.
- [x] Update the OpenAPI schema, `poll_closed` in `Error.code`, and the type exports. Add a second `message.created` example with a poll of two options and one voter, and keep the first one, because clients count its fields. Four tests read these examples and assume one such event: `httpapi/events_test.go`, `MobileClientTest.kt`, and `events.rs` in GPUI and in the terminal. Make them select the first example here, and run the GPUI, terminal, and shared Kotlin tests as well.
- [x] Extend `scripts/test-containers.ts`: call the three operations, and check in `--verify-persistence` that the restored poll keeps its options, voters, and `closedAt`.
- [x] Run `pnpm generate:api`, `pnpm check:api`, `pnpm test:server`, and `pnpm check`. Expect all to pass.
- [x] Commit `feat(server): add polls to text channels`.

### Task 2: Web

**Files:** create `apps/web/src/message-poll.tsx`, `apps/web/src/poll-form.tsx`, and `apps/web/test/polls.test.tsx`. Modify `api.ts`, `errors.ts`, `message-composer.tsx`, `message-history.tsx`, `style.css`, `packages/i18n/src/index.ts`, and `test/e2e/community.spec.ts`.

**Consumes:** the contract of Task 1.

**Produces:**

```ts
api.sendPoll(channelId: string, input: PollInput): Promise<Message>
api.setVote(channelId: string, messageId: string, input: { option: number; active: boolean }): Promise<…>
api.closePoll(channelId: string, messageId: string): Promise<…>
pollTotals(poll: Poll): { votes: number; people: number }
```

- [x] Write failing tests: `pollTotals` counts one person with two votes as `{ votes: 2, people: 1 }`; two quick clicks send one request with `active: true`; a click on the own choice sends `active: false`; a closed poll and an archived channel render no checkbox; `Tak` and `tak` show `pollDuplicate` and disable sending; empty options are not sent; a failed send keeps the contents, and the retry has the same `requestId`; changed contents get a new one; the author's menu has "Close poll" and no "Edit message", and a moderator's menu for that poll has only "Delete message".
- [x] Run `pnpm test`. Expect these tests to fail.
- [x] Implement the poll and the form. Use checkbox semantics in a group labelled by the question. Move focus to a new option field, and after removal to the previous one. Return focus to the entry button when the form closes.
- [x] Add an E2E case with two people: create a poll with one 80-letter option, vote for two options in the second browser, see the names in the first, withdraw one, reload, close, and see that voting is no longer possible. Repeat with the keyboard only. At 390 px, the page does not scroll sideways.
- [x] Run `pnpm check` and `pnpm test:e2e`. Expect both to pass. Check both languages and both themes.
- [x] Commit `feat(web): add polls`.

### Task 3: GPUI

**Files:** create `apps/desktop-gpui/src/app/polls.rs`. Modify `app.rs`, `app/chat.rs`, `chat_view.rs`, `view.rs`, `search.rs`, `server.rs`, `server/events.rs`, and `copy.rs`.

**Produces:** `toggle_vote(message_id, option, cx)` and `close_poll(message_id, cx)` next to `toggle_reaction`, and `Failure::PollClosed`.

- [x] Write failing unit tests in `polls.rs`: totals with one person who chose two options; the next change for an own and a foreign vote; three names and `+N`; form validation of 1, 2, 10, and 11 options, 80 and 81 characters, and duplicates in different letter case; the same contents reuse the request ID. In `events.rs`, decode the poll example.
- [x] Implement the poll in the message and the form panel. Keep pending votes in a set keyed by message and option, like `changing_reactions`. The search panel must treat an open poll form like an open reaction panel.
- [x] In `apps/desktop-gpui`, run `cargo fmt --check`, `cargo clippy --locked --all-targets -- -D warnings`, and `cargo test --locked`. Expect all to pass. Check the form and the poll on Windows and Linux, or record what was not checked.
- [x] Commit `feat(desktop): add polls`.

### Task 4: Android and iOS

**Files:** create `apps/mobile/shared/src/commonMain/kotlin/yapper/Polls.kt`, `apps/mobile/android/src/main/java/pl/yapper/mobile/Polls.kt`, `apps/apple/shared/MessagePoll.swift`, and `apps/apple/shared/PollForm.swift`. Modify `MobileClient.kt`, `Models.kt`, `Copy.kt`, `MobileClientTest.kt`, `MobileContractTest.kt`, `MainActivity.kt`, `AddFiles.swift`, `ApplePlatform.swift`, and `Workspace.swift`.

**Produces:** in `MobileClient`, and with the same names on macOS in Task 5:

```kotlin
fun sendPoll(question: String, options: List<String>, completion: (Boolean) -> Unit)
fun toggleVote(message: Message, option: Int)
fun closePoll(message: Message)
// Polls.kt: Poll, PollOption, Voter, Poll.votes, Poll.people, Voter names as Reaction.who(limit),
// pollProblem(question, options): String? — null, "pollDuplicate", or "invalid_message"
```

- [x] Write failing shared tests: decoding a message with and without a poll; two taps send one request; `active` follows the own vote; a failed `sendPoll` repeated with the same contents keeps the request ID through `pendingSends` under a key separate from messages; a poll sent from a search window returns to the newest messages; `pollProblem` at the limits; `poll_closed` has a text in both languages.
- [x] Implement the shared client, then both interfaces. Hide "Edit message" for polls. Rotation must keep the form contents on Android.
- [x] In `apps/mobile`, run `./gradlew :android:assembleDebug :android:lintDebug :shared:iosSimulatorArm64Test`, then the iOS `xcodebuild` command from its README. Expect success. Check TalkBack, VoiceOver, large text, and the on-screen keyboard over the last option field.
- [x] Commit `feat(mobile): add polls`.

### Task 5: macOS

**Files:** create `apps/apple/macos/Polls.swift` with the types that Kotlin supplies on iOS. Modify `CommunityClient.swift`, `CommunityTypes.swift`, both `Desktop.strings`, `apps/apple/tests/CommunitySmoke.swift`, and the file list of the smoke test in `apps/apple/README.md`.

**Consumes:** the views and the method names of Task 4.

- [x] Extend `CommunitySmoke.swift`: one guest creates a poll, the other votes for two options and withdraws one, the first sees the name, closes the poll, and the next vote ends with `poll_closed`. Run it and expect a failure.
- [x] Implement the types and the client methods.
- [x] Run the smoke test and build the `YapperMac` scheme. Expect success without Swift warnings. Check the form with the keyboard and VoiceOver.
- [x] Commit `feat(macos): add polls`.

### Task 6: Terminal

**Files:** create `apps/terminal/src/polls_view.rs`. Modify `main.rs`, `api.rs`, `app.rs`, `events.rs`, `shortcuts.rs`, `shortcut_view.rs`, `copy.rs`, and `README.md`.

The history shows a poll under its question as `[x] Da Grasso  3  Kuba, Ola, Jan`, one line for each option, then the totals or "Poll closed". F12 opens a list like the file list, with the newest poll first. ↑ and ↓ move between the options of all polls, Enter casts or withdraws a vote, and Esc returns. F12 avoids F11, which many terminals use for full screen.

- [x] Write failing tests: the lines of an open, a closed, and an empty poll; an 80-letter option at 80 columns keeps the count visible; control characters in an option are removed through `safe_text`; Enter on an own vote withdraws it; a second Enter waits; closed and archived polls send nothing; saved shortcuts without `polls` load with F12, or with the next free key when F12 is taken.
- [x] Implement `Shortcut::Polls`, the vote request in `api.rs`, and the view.
- [x] In `apps/terminal`, run `cargo fmt --check`, `cargo clippy --locked --all-targets --all-features -- -D warnings`, and `cargo test --locked`. Expect all to pass. Check an 80 × 24 terminal.
- [x] Commit `feat(terminal): show polls and vote`.

### Task 7: Operations and evidence

**Files:** create `docs/evidence/polls.md`. Modify `docs/product.md` (text communication, guest cleanup, terminal scope), `docs/architecture.md`, `docs/validation.md`, `docs/implementation-plan.md`, and this plan's status.

- [x] Back up an installation with an open and a closed poll, restore it into empty volumes as described in [Operations](../operations.md), and run `--verify-persistence`. Expect the same options, voters, and order.
- [x] Vote from two clients of different kinds at the same time. Expect both votes and the same totals everywhere.
- [x] Confirm that server and ingress logs do not contain a unique question or option.
- [x] Run `pnpm check:full`. Record every check with its result and every platform that was not verified.
- [x] Commit `docs: record poll evidence`.

## Order

Task 1 comes first. Web follows and proves the contract before the native clients copy it. Tasks 3, 4, and 6 are then independent. Task 5 follows Task 4, and Task 7 is last.

Tasks 1 and 2 form a usable release for Web. The other clients show the question as an ordinary message until their task is done.
