# Architecture

## Service boundaries

| Component                 | Responsibility                                                                 | Implementation                                      |
| ------------------------- | ------------------------------------------------------------------------------ | --------------------------------------------------- |
| Web client                | Community UI, voice controls, moderation, administration                       | React, TypeScript, Tailwind, shadcn/ui with Base UI |
| Windows/Linux desktop     | Community UI, saved servers, voice controls, and platform integration          | Rust and GPUI                                       |
| Android, iPhone, and iPad | Community UI, per-origin sessions, and platform audio integration              | Kotlin Multiplatform, Compose, and SwiftUI          |
| macOS                     | Community UI, per-origin sessions, and platform audio integration              | Swift and SwiftUI                                   |
| Landing                   | Public project information and downloads in EN/PL                              | Astro                                               |
| Application server        | Guests, membership, permissions, channels, messages, presence, voice admission | Go                                                  |
| Authentication service    | Owner/moderator credentials and sessions, JWT signing and JWKS                 | Bun, TypeScript, Elysia 2 RC, Better Auth           |
| Media server              | WebRTC media transport and TURN connectivity                                   | Self-hosted LiveKit                                 |
| Database                  | Durable application and authentication data                                    | PostgreSQL; separate databases and database roles   |
| File store                | Contents of the files in messages                                              | S3 API; RustFS by default, or an external service   |
| Public ingress            | Trusted HTTPS and routing to local services                                    | Reverse proxy; implementation default: Caddy        |

All runtime services for one community belong to one Docker Compose project. The landing is deployed independently. Start with one host and one application-server instance. Multi-host clustering, Kubernetes, and federation are deferred.

Build-time tooling is separate from this runtime topology. pnpm owns JS/TS dependencies, Turborepo schedules repository tasks, Vite builds the React client, and Bun executes AUTH. Cargo owns the GPUI desktop build and Rust dependencies. See the [approved toolchain](toolchain.md) for tool ownership and integration.

```mermaid
flowchart LR
    W[React Web] -->|HTTPS and WSS| P[Public ingress]
    Dsk[Windows and Linux Rust / GPUI] -->|HTTPS and WSS| P
    P --> G[Go application server]
    P --> A[Elysia / Better Auth]
    G -->|Admitted signaling| L[LiveKit]
    W <-->|WebRTC / TURN| L
    Dsk <-->|WebRTC / TURN| L
    G -->|JWKS / account validation| A
    G -->|Media grants / moderation| L
    G --> D[(Application database)]
    A --> E[(Authentication database)]
```

The diagram shows the architecture for the first private release. HTTP ingress and media transport have distinct network requirements. Stage 1 must verify domains, public address advertisement, certificates, exposed ports, and restrictive-network fallback together. Additional media/TURN hostnames may be required even though users enter one community address.

## Native desktop direction

Rust and [GPUI](https://gpui.rs/) target Windows and Linux. GPUI renders the desktop interface. Native Rust code handles HTTP, WebSocket, session storage, and media integration. Web and all desktop clients share the versioned server contract and product behavior, including EN/PL copy. Go remains authoritative for application permissions and LiveKit continues to carry voice.

Stage 2 validated a GPUI prototype and Stage 4 built the native client for Windows and Linux. The first private release baseline uses Web on macOS. The native Swift macOS client is implemented in Stage 7 and has its own acceptance checks. The Stage 1 Electron development shell has been removed. See the [desktop verification record](evidence/stage-4-desktop.md) and [macOS verification record](evidence/stage-7-macos.md).

## Native mobile direction

[Stage 6](plans/stage-6-mobile-plan.md) uses Kotlin Multiplatform for shared HTTP, event handling, and community state. The Android interface uses Kotlin and Jetpack Compose. The iOS and iPadOS interface uses Swift and SwiftUI. Both use the same versioned server contract as Web and desktop. Platform code owns secure storage, the LiveKit SDK, microphone permission, audio routing, and background call lifecycle. Go remains authoritative for admission and permissions. The macOS target implements the same protocol in Swift. Foundation handles HTTP and event sockets, Keychain stores credentials by origin, and the LiveKit Swift SDK handles media. Apple clients share SwiftUI components and the Swift room adapter. Only the mobile Apple target links the Kotlin framework.

## Terminal client direction

The Rust/Ratatui client uses the v1 API, ticketed application events, and Go-gated LiveKit bearer signaling. It keeps guest credentials in an OS-backed store scoped by server origin. Staff sign in with a temporary Better Auth session and use the same Go authorization as the other clients. The platform and audio acceptance results are tracked in the [Stage 8 verification record](evidence/stage-8-terminal.md).

## Identity and authorization

Go owns the community's participant identifiers and permissions. Better Auth owns registered-account authentication. A binding from a trusted authentication issuer and subject to a participant identifier connects them; Go never queries Better Auth's database directly.

Guests use a server-issued opaque credential and a persistent participant ID. Technical defaults:

- Browser guest credentials use same-origin secure HttpOnly cookies. Browser storage holds preferences and non-secret UI state, not privileged bearer tokens.
- GPUI, mobile, and native macOS scope sessions by full server origin and use OS-backed credential storage. They issue application event tickets through the same API as Web. Consult the platform evidence for restart, logout, server switching, and revocation coverage.

Registered users authenticate with Better Auth. Its JWT plugin issues a short-lived token for Go to verify using JWKS. Validate the configured issuer, intended audience, signature algorithm, expiry, and subject. Fetch keys only from the installation's configured trusted issuer. A token-provided URL must never choose the trust source.

A password change ends every other session of the account. "Sign out everywhere" also ends the current one. Go sees both through the same session check that covers a normal sign-out. AUTH removes expired sessions when it starts and every hour.

Cache JWKS with bounded refresh and planned key overlap during rotation. Unknown keys or invalid tokens fail closed. Established guest chat and voice must continue during AUTH downtime. Valid registered-user tokens may continue within their expiry and cached-key policy; new login and refresh depend on AUTH availability. Test and document these boundaries.

JWT verification establishes identity; Go checks current roles, bans, and channel access at each privileged operation. Token expiry is not a substitute for immediate moderation or account revocation. Stage 1 defines and tests account/session revocation propagation from AUTH to Go, including active WebSocket connections. Keep this integration behind a small interface.

Public registration is disabled initially. Host-authorized setup creates the owner; the owner provisions local moderator accounts through Go and the private AUTH API. Future Google sign-in and participant accounts are extensions, not active features. No central account provider is required.

mTLS is deferred. Public access is routed through HTTPS. The optional [internal TLS profile](operations.md#post-quantum-transport) requires TLS 1.3 with hybrid key exchange on the private Compose network for application, authentication, signaling, and database traffic. Its LiveKit TLS proxy forwards only over loopback within LiveKit's network namespace. Databases and internal management endpoints are not exposed as public ports.

## Application protocols and persistence

Implementation defaults are a versioned HTTP JSON API with an OpenAPI contract, and WebSocket events for messages, presence, and channel changes. Share generated transport types with TypeScript clients; keep the protocol usable from Swift, Kotlin, and Rust.

Persist messages before acknowledging delivery or broadcasting committed events. Give sends a client-generated request identifier and enforce deduplication across retries. Clients reconcile by authoritative message IDs. After reconnect, recover durable history through the API; ephemeral events may be replaced by a current-state snapshot.

Go owns installations/settings, participants, account bindings, memberships, invitations, bans, categories, channels, messages, and moderation audit records. AUTH owns accounts, credentials, sessions, and signing-key persistence. Each service owns migrations for its own database and uses its own least-privilege database role.

Go applies numbered SQL files from `server/internal/community/migrations` in one transaction and records each version in `schema_migrations`. `0001_schema.sql` holds the complete schema. No installation exists yet, so until the first release schema changes go into that file, and development databases are created again. After it, add each change as the next numbered file and leave released files unchanged. Go refuses a database whose recorded version is newer than the release.

Database sessions limit a statement to 10 seconds, a lock wait to 5 seconds, and an idle transaction to 30 seconds. A setting in the connection string takes precedence. An API request has 12 seconds for its database and AUTH work, except the event stream. Go logs statements of 500 ms or longer without their arguments.

Use foreign keys and indexes suited to stable message pagination and participant references. Treat invite redemption and usage limits transactionally. Keep presence ephemeral; do not require Redis solely for presence on the initial single-node deployment. Deleting a text channel removes it from the catalog at once and queues its messages, which a background worker deletes in batches. Reads check that the channel still exists, so queued messages are not returned. Evaluate any LiveKit Redis requirement against the pinned deployment version in Stage 0 and record the outcome.

Go stores the files of messages through the S3 API as `attachments/<id>` and never changes a stored object. PostgreSQL holds the name, size, SHA-256 digest, and message of each file. Uploads and downloads pass through Go, so clients never reach the file store, and access follows the participant's current rights. Go removes the metadata of JPEG, PNG, WebP, and GIF images while the bytes pass, without decoding the picture.

Deleting a message detaches its files in the same transaction. A worker then deletes the object first and the row second, so a failure leaves work to repeat and no unknown object. It also deletes files that were not sent within 24 hours. The application starts and chat works while the file store is unavailable. See the [attachment design](plans/attachments-plan.md).

A reaction is a row with the message, the participant, and the emoji, so it cannot count twice. It is deleted with its message. A message has two revisions: `revision` changes with every visible change and drives synchronization, and `body_revision` changes with its text and protects edits. See the [reaction design](plans/reactions-plan.md).

A poll is a message whose text is the question, so history, unread marks, search, retention, and deletion need no separate rules. Its options and votes have their own tables. A vote is a row with the option and the participant, so it cannot count twice. Closing and voting lock the channel, so no vote counts after closing. A vote names the wanted state, and a client ignores a repeated press on the same option for half a second. A vote response identifies the committed message revision so updates from other voters cannot displace an accepted choice before the matching history arrives. The message carries one voter directory and ordered references per answer. See the [poll design](plans/polls-plan.md).

Message search runs in PostgreSQL with trigram indexes on message text and file names, so it needs no separate service. The query arrives in the body of a `POST` request and stays out of URLs, and Go logs neither the query nor the arguments of a slow statement. Clients keep the query and its results in memory only. See the [search design](plans/message-search-plan.md).

A client opens a found message as a separate window of the history, read with `around`, and extends it with `before` and `after`. Its live history stays untouched until the window reaches the newest message. Messages in the window are not reported as read before that.

## Media admission and moderation

Go checks membership and permissions before issuing a narrowly scoped, short-lived LiveKit grant. Clients never receive a LiveKit server secret. Media identity is tied to the authoritative participant ID, not a user-selected nickname.

Go coordinates kick, ban, room departure, channel archival and deletion, and forced mute with LiveKit. Moderation changes and voice grant invalidations commit together. Go closes affected signaling connections, removes the corresponding LiveKit identities, and retries incomplete removals. LiveKit may leave a removal unanswered while it cleans up the same participant, so Go also accepts the participant's absence as a completed removal. Deleting a voice channel moves its current grants to the pending-removal table in the same transaction. That table keeps the original room and participant identifiers independently of the live catalog. A forced-muted identity can obtain a fresh subscribe-only grant. Lifting the mute revokes that grant so the next join receives current publication permissions. Self-hosted LiveKit can still accept valid tokens at its private port, so all public signaling must pass the Go gate.

LiveKit sends the joins and departures of participants who publish nothing in batches every 3 seconds, with no setting for that interval. After each admitted signaling connection, Go waits until the participant is active, then flips the unused metrics permission and keeps the others LiveKit already holds. It skips participants already marked as publishers. LiveKit broadcasts that change at once. If the participant may publish and its publishing transport is connected, LiveKit also announces its departure without the batch delay. Departures of forced-muted participants can still take up to 3 seconds to appear. The departure part relies on LiveKit 1.14.1 internals, so run the Web E2E voice tests when upgrading LiveKit.

Go stores the latest verified guest address for optional IP blocking. The ingress reconstructs that address from the actual connection. A block supplements credential bans and applies to new and existing guest connections from the address. IP addresses stay out of the participant and audit responses. Live WebSocket connections check current membership and kick generation. Role changes take effect at the permission check regardless of token issue time.

Chat history is stored in PostgreSQL and transported by the application protocol, not treated as durable LiveKit room data. Audio is not recorded. The Web client serializes active room replacement, and every leave identifies its own grant. A channel change sends no leave, because the new grant revokes the earlier identity; the client releases that identity itself only when no grant arrives. A network recovery request can replace its previous grant only while it is still current and unrevoked. PostgreSQL tracks pending LiveKit removals so a replacement grant does not start voice alongside a stale session.

GPUI uses the LiveKit Rust SDK with signaling through Go. The [desktop verification record](evidence/stage-4-desktop.md) records verified behavior and remaining platform checks. Android and Swift use bearer media grants through the same Go gate. See the [signaling contract](contracts.md#voice-switching-and-recovery).

## Compatibility investigations

These checks are tracked in the stage evidence. Refer to [Validation](validation.md) for outstanding release gates.

1. Pin the Elysia 2 release line, Bun, Better Auth, and JWT/JWKS integration. Run login, expiry, rotation, and revocation tests.
2. Stage 1 covered guest credential persistence and registered login in Web, and guest credential persistence in the Electron development shell, since removed. Verify both flows in Web and on the Windows and Linux GPUI packages before the first private release.
3. Demonstrate enforceable media moderation with self-hosted LiveKit.
4. Validate mobile browser devices, reconnect, and foreground audio on real devices.
5. The repository uses `bun lint` with the `@shadcn/lint` JS plugin, Bun fmt for supported files, and standalone Oxfmt for `.astro` source. See the [development checks](development.md#javascript-and-typescript-quality).

Record the failing behavior, evidence, and proposed alternative when an implementation blocker requires changing an approved technology.

## Upstream references

References from the initial architecture review. Use the checked-in manifests and lockfiles to identify deployed versions.

- [Elysia and Better Auth](https://elysiajs.com/integrations/better-auth)
- [Elysia 2 Beta](https://elysiajs.com/blog/elysia-20)
- [Better Auth JWT/JWKS](https://better-auth.com/docs/plugins/jwt)
- [Better Auth PostgreSQL](https://better-auth.com/docs/adapters/postgresql)
- [LiveKit self-hosting](https://docs.livekit.io/transport/self-hosting/)
- [LiveKit deployment and TURN](https://docs.livekit.io/transport/self-hosting/deployment/)
- [LiveKit distributed deployment](https://docs.livekit.io/transport/self-hosting/distributed/)
