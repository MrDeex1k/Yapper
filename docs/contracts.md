# Yapper v1 protocol contract

Web and native clients use the versioned HTTP API, the ticketed application event stream, and separate LiveKit signaling. The authoritative HTTP schema is [`packages/api/openapi.json`](../packages/api/openapi.json). `pnpm check:api` checks the generated TypeScript types. The identity probe verifies the token subject. Community access is checked separately.

## Implemented HTTP boundary

- `GET /api/v1/health`: public, returns `{ "status": "ok", "service": "yapper", "version": "0.0.0" }`.
- `GET /api/v1/identity`: requires an AUTH bearer token; returns `{ "subject": "..." }`. Missing/invalid token is 401. This is a compatibility probe, not a participant profile or role lookup.
- `/api/auth/*`: Better Auth's pinned HTTP contract. Public sign-up is closed. Host-authorized setup provisions the owner through the private AUTH API.
- Application responses use JSON, `Cache-Control: no-store`, and `X-Content-Type-Options: nosniff`.

## Stage 1 conversation contract

Go is authoritative for participant IDs, membership state and current roles. An AUTH `(issuer, subject)` binding identifies an account; a JWT role claim never authorizes an operation. A guest uses an opaque HttpOnly cookie in Web. Secrets never enter browser localStorage.

Versioned HTTP resources cover setup state, guest admission, current participant, invitations, channels, messages and media admission. Errors carry a stable `code` translated by clients, never an unfiltered database exception. `Error.code` in the OpenAPI document is the closed list of codes. A Go test compares it with the codes in the handlers. Validate unknown fields, body sizes, identifier formats and UTF-8 text at ingress. Require an exact trusted Origin for cookie-authenticated mutations and WebSocket upgrades.

A message send includes a client-generated UUID request ID. The unique key is `(participant_id, request_id)`; retries return the original committed message, while reuse with a different payload fails. Persist before returning success or broadcasting. Pagination uses a server-assigned monotonic sequence as a cursor, not timestamps alone.

Request a single-use ticket from `POST /api/v1/events/ticket`, then upgrade `GET /api/v1/events` with the installation Origin and subprotocols `yapper.v1` and `yapper.ticket.<ticket>`. Tickets expire after 10 seconds. Obtain a fresh ticket on reconnect.

WebSocket envelopes use `{ "version": 1, "type": "...", "payload": {...} }`. The `Event` schema in the OpenAPI document describes each event type. [`packages/api/event-examples.json`](../packages/api/event-examples.json) holds one example per type; tests of the server, Web, mobile core, Windows/Linux client and terminal read the same file. Revocation closes the connection. Durable message state is reconciled from HTTP history on reconnect; presence is replaced by a fresh snapshot. Bound frames, write queues and idle time. Disconnect slow consumers instead of accumulating unbounded buffers.

The server sends a protocol ping every 20 seconds and closes a stream whose peer does not answer within 10 seconds. It also sends a `heartbeat` event after 20 seconds without an outgoing event, because browsers do not expose protocol pings. `ready` announces this with `"heartbeat": 20`. A client that saw that field treats a stream without any event for more than two intervals as lost and opens a new one. Clients ignore unknown event types.

A stream closes with `1012` when the server restarts and with `4001` after a kick. A stream whose access ended closes without a code; the next ticket request then returns the reason. After `1012` or a lost connection, clients reconnect with a growing, randomized delay. A client that can observe the network or its own foreground state also retries at once when either returns.

The shared API package exports generated transport types. Web and Go workspace dependencies include the contract in Turbo invalidation. `POST /api/v1/voice/leave` accepts an optional media identity so stale cleanup does not revoke a replacement session.

## Stage 2 admission controls

Only owners may change admission or manage invitations. `POST /api/v1/admission` changes the mode and `GET /api/v1/state` reports it to joining clients. Changing the mode preserves previously admitted identities.

`POST /api/v1/invitations` accepts optional `expiresInHours` and `maxUses` values. An empty request retains the Stage 1 defaults of 24 hours and one use. Zero disables the corresponding limit. Creation returns the opaque code once. Joining with an unknown, expired, used or revoked code returns `403 invalid_invitation`. The list returns IDs, creation times, expiry, remaining uses, and revocation state. Unlimited fields are `null`.

`POST /api/v1/invitations/{id}/revoke` is idempotent for existing invitations. Revocation prevents future use in closed mode. Open mode admits guests without consuming an invitation, and existing memberships survive revocation and subsequent mode changes.

## Channel catalog

`GET /api/v1/me` includes ordered categories and channels. A channel exposes its category UUID (empty when uncategorized) and archival state. Owners and moderators can create and rename categories, move them up/down, and create, rename, move, categorize, and archive text or voice channels. Channel moves are relative to others of the same kind in the same category. Archiving preserves IDs and text history, rejects new messages, edits and grants with `403 channel_archived`, and revokes live media in that channel.

`POST /api/v1/channels/{id}/delete` permanently removes an active or archived channel and its stored messages from the live database. Only the owner may call it. It returns `200 {"saved":true}` when the channel is already absent so an owner can retry safely. Moderation audit entries retain their action metadata and lose references to deleted messages. Voice grants stop authorizing immediately, and pending LiveKit removals survive the database deletion so they can be retried.

`catalog.changed` is a version 1 event with an empty payload. Refresh `/api/v1/me` on that event and on `ready` to cover changes while disconnected.

After permanent deletion, the channel disappears from `/api/v1/me`. For a valid channel UUID and an authorized reader, the timeline and legacy history endpoints return `200` with an empty `messages` array. The change feed returns `200` with an empty `changes` array. The timeline also returns `before: 0`, `after: 0`, and `revision: 0`. Use the refreshed catalog to detect a deleted channel, clear any cached history for it, and select another text channel if one is available. Sending to a deleted channel returns `403 access_denied`.

## Membership and moderation

- `POST /api/v1/moderators` provisions a local username/password account for the owner and returns `saved`, the effective `role` and `banned`. A retry with the existing credentials preserves the community ID, role and ban state. A conflicting username is 409. Public signup stays disabled.
- `POST /api/v1/participants/{id}/password` lets the owner replace the password of another registered account. It accepts `{"password": "..."}` with 12 to 128 characters, ends all sessions of that account, records `reset_password` in the audit log, and returns `200 {"saved":true}`. The audit record is written before AUTH changes the password and updated afterwards. A 503 can mean that AUTH refused the change or that its answer was lost, so read the record's `outcome` before retrying. The owner's own password is not accepted here.
- `POST /api/auth/account/password` lets any signed-in account change its own password. It accepts `{"currentPassword": "...", "newPassword": "..."}` with a new password of 12 to 128 characters and returns `200 {"saved":true}`. The session that made the change stays valid and every other session ends. Errors carry a `code`: `400 wrong_password`, `400 invalid_password`, and `429 try_later`.
- `POST /api/auth/revoke-sessions` with an empty JSON object ends every session of the account, including the current one.
- Sign-in attempts are limited over 15 minutes to 10 for one account from one address and 100 for one account from all addresses. A limited request returns 429.
- Staff can read `GET /api/v1/participants` in UUID-ordered pages of 50 via `after`, or look up a single member via `target`. The newest 100 audit records are at `GET /api/v1/moderation/audit`. `outcome` is absent for a completed action, `failed` when the action was not carried out, and `unknown` when the server could not confirm it. These responses contain identity or action metadata without network addresses or credentials.
- `GET /api/v1/participants?view=roles` is owner-only and returns eligible registered participants and moderators. Use `q` for a nickname or participant ID substring, `role` to filter, and `after` to paginate the filtered results.
- `POST /api/v1/participants/{id}/remove-from-voice` accepts `channelId` and `mediaIdentity`. Staff can remove eligible targets under the same hierarchy as other moderation. The server revokes exactly that grant, queues LiveKit removal, records `remove_from_voice` in the audit log, and emits `members.changed` after commit so open audit views can refresh. A stale grant returns `200 {"saved":true,"removed":false}` without emitting an event. A removed participant retains text access and can manually rejoin voice.
- `POST /api/v1/participants/{id}/moderate` supports kick, ban, unban, forced mute/unmute and moderator grant/revocation. Only the owner can change roles, and the target needs an existing account. The existing `/ban` endpoint still performs an identity ban.
- Ban with `blockIp: true` also blocks guest traffic observed at the target's last verified IP. An unban releases that identity's associated IP blocks. Other bans on the same address still apply. Signed-in accounts continue to use their identity permissions.
- `members.changed` has an empty payload. Refresh `/api/v1/me` and any open moderation view. `me.account` distinguishes a signed-in account from a guest even after demotion, and `me.participant.micMuted` reports enforced mute.
- A kick increments the participant's connection generation and invalidates earlier WebSocket tickets and the active voice grant. A live WebSocket closes with code `4001`. A fresh ticket is available when the user reconnects. A ban refuses the credential and replayed grants, including admission retries using the banned cookie.
- Forced mute and its removal invalidate the current media session. Rejoining obtains a new grant, with `canPublish: false` while forced mute is active. Those grants retain subscribe permission. The Go signaling gate rejects earlier revoked identities even when self-hosted LiveKit would accept their signed tokens directly.

## Message lifecycle

The original `GET /channels/{id}/messages?after={sequence}` returns live messages. Use `GET /channels/{id}/timeline` for the newest 50 in chronological order. Pass its `before` sequence to load older messages exclusively of that item. A zero `before` means there is no older page. The page and its concurrent-safe `revision` are read together in one repeatable-read snapshot.

The timeline accepts at most one of `before`, `after`, and `around`, including zero-valued parameters. Supplying multiple cursors returns `400 invalid_request`. `after=S` returns up to 50 live messages strictly above S. `around=S` returns up to 25 below S and up to 25 from S upward. S can be deleted; its neighbours are still returned. Each page stays chronological. `before` is the oldest returned sequence when older live messages exist, otherwise zero. `after` is the newest returned sequence when newer live messages exist, otherwise zero. The newest page has `after: 0`; an empty page has both cursors zero. Archived channels remain readable; deleted channels return an empty page with zero cursors and revision.

After the initial page, fetch `/channels/{id}/messages/changes?after={revision}` on `ready`, `message.created`, or `messages.changed` for that channel. The latter event contains only `channelId`. Each change carries the current message or a `null` tombstone. Consume batches of 100 until there are fewer and advance to the last revision.

`message.created` carries the whole message and `previousRevision`, the revision of the channel's last change before it. A client whose known revision equals `previousRevision` adds the message and advances to its `revision` without a request. In every other case, including an older server that omits the field, it reads the changes. A response that was already on its way must not move the known revision back.

`me.unread` lists the text channels with messages from other people after the participant's last read position. `POST /channels/{id}/read` with `{"sequence": n}` moves that position. It never moves back or past the newest message, and it returns `200 {"saved":true}` when nothing changed. The other sessions of the same participant receive `channel.read` with `channelId` and `sequence`, and clear their mark when they hold nothing newer. If the newest sequence is unknown, clients check `me.unread` again before clearing the mark. A `messages.changed` event for a marked channel also triggers this check because the last unread message may have disappeared. Clients group such checks for 250 ms, so a burst of deletions causes one request. A `channel.read` that arrives while `/me` is being read also triggers the check, because that response may still list the channel. No other participant can see a read position.

Read older pages and changes in sequence to prevent a stale page from resurrecting a deletion. The feed collapses multiple changes to the same message into its latest state.

Authors edit via `POST /channels/{id}/messages/{message}/edit` with the edited body and the `bodyRevision` of the text that the author saw. Only an edit changes `bodyRevision`, so a reaction never makes an open edit stale. Authors and current staff delete via `.../delete`. Archived channels accept authorized deletions and reject edits and sends. Edits preserve the message ID and creation sequence. In a writable channel, an identical send retry after an edit returns the current message with the original ID. A retry after message deletion or expiry returns `410 message_gone`. Staff deletions of other participants' messages add an audit record with the target message ID.

The owner reads or sets `/message-retention` with `days` from 0 to 36500. Zero keeps messages indefinitely. The server erases expired bodies across all text channels in bounded batches from startup and once per minute. A change to the limit takes effect on the next pass. IDs, ordering data and retry keys are retained after erasure. Coordinated backups can still contain older content until the backup expires.

## Attachments

1. `POST /attachments` with `{name, size}` checks the limits, reserves the space, and returns an ID.
2. `PUT /attachments/{id}/content` sends the raw bytes. Their number must match `size`. Repeating the upload of a stored file succeeds.
3. `POST /channels/{id}/messages` takes up to 4 of these IDs in `attachments`. The body may be empty when the list is not. The list belongs to the payload that a retry with the same request ID must repeat.

`POST /attachments/{id}/delete` discards a file that was not sent. A participant holds at most 8 such files; a new one replaces the oldest. `GET /attachments/{id}/content` returns the file and supports ranges. Until a file is sent, only its uploader can read it. The response is always a download with `nosniff`, and its type is one of the four preview types or `application/octet-stream`.

`Message.attachments` lists `id`, `name`, and `size`. `image` with `type`, `width`, and `height` is present only when a client should show a preview. Clients must treat `name` as untrusted text and must not use it as a path.

| Status and code              | Meaning                                                             |
| ---------------------------- | ------------------------------------------------------------------- |
| `413 attachment_too_large`   | The file is larger than 104,857,600 bytes                           |
| `409 storage_full`           | The space set by the owner is used up, or uploads are off           |
| `400 invalid_image`          | The image is damaged, so its metadata cannot be removed             |
| `410 attachment_unavailable` | The file was deleted, or expired before it was sent                 |
| `503 storage_unavailable`    | The file store cannot be reached. Chat still works                  |
| `429 try_later`              | More than 3 uploads or 16 downloads of one participant run together |

A transfer has no total limit of 12 seconds like other requests. It ends after 30 seconds without progress or after 2 hours. The owner reads and sets the space with `GET` and `POST /attachment-storage`.

## Reactions

`POST /channels/{id}/messages/{message}/reactions` with `{emoji, active}` adds or withdraws one reaction of the caller. The request names the wanted state, so a retry is safe. `emoji` is one of the 40 entries of [`reactions.json`](../packages/api/reactions.json), byte for byte. Clients offer them in that order, and the first six are the quick choice.

`Message.reactions` lists each used emoji once, in the order in which it first appeared, with the `id` and `nickname` of everyone who chose it. The count is the length of that list. A change gives the message a new `revision` and publishes `messages.changed`. It does not change `editedAt`, `bodyRevision`, or unread state.

An archived channel answers `403 channel_archived`, and a deleted message answers `410 message_gone`. A participant can change 60 reactions per minute, with bursts of 20.

## Polls

A poll is a message. Its question is `body`, and `Message.poll` is absent for every other message.

`POST /channels/{id}/polls` with `{requestId, question, options}` stores a poll and publishes `message.created`. The question has 1 to 200 characters. There are 2 to 10 options of 1 to 80 characters, and they must differ in more than letter case. All of them are single lines. To compare options, normalize to NFC, map `İ` to `i`, lowercase without locale-specific rules and map `ς` to `σ`. Preserve the submitted spelling for display. A poll shares the rate limit of messages. A retry with the same request ID, question, and options returns the stored poll, also after votes or closing. Any other payload with that request ID returns `409 conflict`.

`POST /channels/{id}/messages/{message}/votes` with `{option, active}` casts or withdraws one vote of the caller. `option` is the index in `poll.options`. The reply includes `saved: true` and the message `revision` under the channel lock, including for a repeated vote. Clients use the confirmed choice for subsequent clicks until they receive that revision or a newer one. The request names the wanted state, so a retry is safe, and a person can vote for several options. `POST .../close` with `{}` ends the voting. Only the author can do that, and it is final.

`poll.options` keeps the order from the request. `poll.voters` contains one `{id, nickname}` per person. Each option has its `text` and a `voters` array of zero-based indices into that list in voting order. Resolve indices only within the returned poll. They may change with each revision. `poll.closedAt` is present once the poll is closed. A vote or closing gives the message a new `revision` and publishes `messages.changed`. It does not change `editedAt`, `bodyRevision`, or unread state. An edit of a poll returns `400 invalid_message`. Deletion and retention remove the poll with its votes.

A vote after closing answers `409 poll_closed`. An unknown option or a message without a poll answers `400 invalid_request`. An archived channel answers `403 channel_archived`, and a deleted poll answers `410 message_gone`. A participant can change 60 votes per minute, with bursts of 20, separately from reactions.

## Voice switching and recovery

A manual join sends the channel ID to `POST /api/v1/voice/grant`. The service invalidates the old identity and finishes pending LiveKit removals for that participant before returning the new grant. Leave requests with a media identity affect that identity or its still-pending automatic replacement.

After an established room's SDK reconnect attempts end with a transient disconnect, clients can request a fresh grant with the previous `resumeIdentity` and the same `channelId`. Go checks both against the current unrevoked media session while rotating the grant. If LiveKit cleanup fails, the same resume request can retry that pending replacement. A kick, ban, forced mute, archival, stale identity, or manual leave prevents that automatic recovery. Clients use a manual join to return to an available room with current permissions. An automatic replacement starts muted and keeps the user's deafen setting. A manual join or leave resets it.

A client replaces a dropped call at most twice in a row. It regains those attempts after the call was connected for at least 10 seconds without interruption. Time spent reconnecting does not count. The terminal client has no automatic recovery.

A join that loses to a newer join, a leave, or moderation after its session was saved returns `409 conflict`. Clients do not repeat it.

Browser and GPUI signaling send the grant in the `access_token` query and use the exact installation `Origin`. The native Android and Swift SDKs send the media grant as `Authorization: Bearer`. Their requests may omit `Origin`. A supplied origin must match the installation, and a request with both credential formats is rejected. Both formats use the same token, session, and membership checks. The application event WebSocket still uses the installation origin and its own ticket.

## Rejected tokens and unavailable dependencies

The API returns `403 access_denied` for both a rejected account token and a missing permission. A signed-in client that used a cached token requests one fresh token and repeats the request once after `401` or `403 access_denied`. This is safe because the server denies access before it changes anything. Codes such as `participant_banned`, `ip_blocked`, and `origin_denied` are final.

When Go cannot reach AUTH or PostgreSQL, it returns `503 service_unavailable`. Clients keep the session and do not treat this response as a sign-out. Open event streams stay connected while their access cannot be checked for up to 15 seconds, then close so that the client reconnects. A completed check that denies access still closes the stream at once.

## Native client conformance

GPUI, Android, iPhone, iPad, and macOS use this contract for admission, chat, and voice. Guest requests carry the server-issued cookie and the installation Origin. Registered sessions use AUTH tokens for application authorization. Native clients hold their own credentials for each origin. See the [platform evidence](validation.md) and [Stage 8 plan](plans/stage-8-terminal-plan.md).

## Message search

`POST /api/v1/messages/search` requires an admitted participant. The JSON body is `{query, channelId?, before?}`; the response is `{results, before}`. Search reads all channels, including archives and messages predating admission. An unknown or deleted channel returns an empty page. Deleted and expired messages and detached uploads are excluded.

Queries contain 3–100 Unicode characters and at most eight whitespace-separated words. At least one word must contain three consecutive Unicode letters or digits; otherwise the response is `400 invalid_request`. Matching uses NFC, case folding and the fixed Polish-letter transliteration. Each word must occur literally in the message text, or each in one attachment name; `%`, `_` and `\` are literal. Words may occur in any order. The per-participant allowance is 60 requests per minute with a burst of 20. A participant can run two searches at once, and all searches together use at most half of the server's database connections. Beyond any of these limits the response is `429 try_later`. A search that takes longer than 5 seconds fails. Queries must never be logged or stored by clients.

Results contain `messageId`, `sequence`, `channelId`, `authorId`, `nickname`, `createdAt`, `excerpt`, and optional `fileName`. The two text fields are arrays of `{text, match}` segments using the original spelling normalized to NFC. Excerpts contain at most 160 characters excluding added `…`, surround the first match, and replace line breaks with spaces without splitting combined characters. Messages without text have an empty excerpt. `fileName` is present when a name matches. Results are unique per message, newest first, 25 per page. Pass the returned `before` exclusively to continue; zero means no more results.
