# Validation and release evidence

Stages 0–3 passed their scoped acceptance gates and the maintainer closed Stage 4 on 2026-11-24. The first-release clients are GPUI on Windows and Linux and Web on supported browsers. This page holds the gates and checklists. The records below hold what was run, on which platform, and what stayed unverified.

## Records

| Area                           | Records                                                                                                                                                                                                                                                                                                                                      |
| ------------------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Stages 0–2                     | [Stage 0](evidence/stage-0.md), [Stage 1](evidence/stage-1.md#acceptance-run--2026-11-21), [Stage 2](evidence/stage-2-acceptance.md)                                                                                                                                                                                                         |
| Operations and capacity        | [Stage 3](evidence/stage-3-automated.md#stage-3-implementation-verification), [conversation during load](evidence/stage-3-automated.md#physical-acceptance-under-load), [Go server concurrency](evidence/go-server-concurrency.md), [PostgreSQL 19 chat](evidence/postgresql-19-chat.md), [post-quantum transport](evidence/post-quantum.md) |
| Clients                        | [Desktop](evidence/stage-4-desktop.md), [mobile](evidence/stage-6-mobile.md), [macOS](evidence/stage-7-macos.md), [terminal](evidence/stage-8-terminal.md), [server management](evidence/contextual-server-management.md), [conversation feedback](evidence/conversation-feedback.md)                                                        |
| Go, Rust, and browser analysis | [Stage 7.5](evidence/stage-7-5-verification.md)                                                                                                                                                                                                                                                                                              |
| Attachments                    | [Attachments](evidence/attachments.md)                                                                                                                                                                                                                                                                                                       |
| Reactions                      | [Reactions](evidence/reactions.md)                                                                                                                                                                                                                                                                                                           |
| Polls                          | [Polls](evidence/polls.md)                                                                                                                                                                                                                                                                                                                   |
| Message search                 | [Message search](evidence/message-search.md)                                                                                                                                                                                                                                                                                                 |
| Settings redesign              | [Settings](evidence/settings-redesign.md)                                                                                                                                                                                                                                                                                                    |
| Repository review, 2026-12-22  | [P0](evidence/review-p0-2026-12-22.md), [P1](evidence/review-p1-2026-12-22.md), [external review](evidence/review-followup-2026-12-22.md), [P2](evidence/review-p2-2026-12-22.md), [P3](evidence/review-p3-2026-12-23.md)                                                                                                                    |
| Dependency refresh             | [2026-12-22](evidence/dependency-refresh-2026-12-22.md)                                                                                                                                                                                                                                                                                      |

Use the [Dockerfile](../Dockerfile), [Compose configuration](../compose.yaml) and selected overlays for the current image versions and digests. Dated checks describe the builds tested at the time. Their exact inputs are available in Git history.

## Container permissions, 2026-12-26

On macOS arm64 with OrbStack, Docker 29.8.2 and Compose 5.5.0, the following checks covered the [container permissions](operations.md#container-permissions) and the existing recovery gate.

- `pnpm check:full` passed, including repository formatting, lint, type checks, builds, Go analysis and race tests (166 passed, two expected skips), AUTH integration and all 43 API operations. Docker inspection checked nonzero UID/GID, read-only root, dropped capabilities and `no-new-privileges` on three development containers and eight application containers including migrations. Stopping and starting through Compose preserved the guest, message, file and reactions.
- A second `pnpm check:full` built AUTH, server and ingress once each. The migration jobs reused those images. After cleanup, Docker listed no project containers, volumes or images, including untagged images with the test project's Compose label.
- A disposable internal TLS deployment accepted the expected certificates and rejected untrusted and plaintext connections in the existing smoke checks. A coordinated backup verified and restored both databases and two files into a separate project. The persistence and internal TLS checks passed on that project.
- `pnpm test:turn` passed with the non-root router, ingress, LiveKit and test client, including HTTPS routing and a bidirectional relay. Compose validated the combined TURN, public and internal TLS overlays with and without external S3, plus the capacity, browser and attachment overlays.
- Public ACME issuance and renewal, a deployment on a public host, native Linux host bind-mount ownership, external S3 traffic, public TURN and physical audio remain unverified. OrbStack maps bind-mount ownership for the container user. Check [service account permissions](operations.md#container-permissions) on the deployment host.

## Review fixes after P3

Static review covered the web session guard and draft confirmation, read markers on all clients, cached history on Web, mobile and macOS, the PostgreSQL read cursor bound, idle heartbeats, update recovery and TURN certificate replacement. Inactive histories retain the newest 500 messages and use the existing cursor for older pages.

A follow-up closed the remaining gaps. Web rejects a refreshed token that belongs to another account. It keeps message drafts and an open edit across a reload in the same tab, and clears them at sign-out. All clients check again when a read on another device arrives during a community read, and native clients group these checks for 250 ms as Web does.

Checks run on 2026-12-23 against the uncommitted changes on top of `eab0466`:

| Check                                                                      | Result                                                                                     |
| -------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------ |
| `pnpm check`                                                               | Passed                                                                                     |
| Web E2E on a disposable Compose stack                                      | 30 of 30 passed in Chromium, Firefox and WebKit                                            |
| Event policy, terminal and GPUI on Linux arm64: format, Clippy, unit tests | Passed: 9, 40 and 37 tests. The ignored GPUI live smoke test did not run                   |
| macOS Debug build                                                          | Passed                                                                                     |
| Shared Kotlin tests on the iOS simulator target                            | 40 passed                                                                                  |
| Go with PostgreSQL and LiveKit, AUTH integration, container stack          | Passed: 116 Go tests, with `TestTURNDeployment` and `TestExternalAuth` skipped as intended |

The server now announces voice participants without waiting for LiveKit's 3-second batch. Two muted people in Chromium on a disposable Compose stack saw these delays, measured on 2026-12-23:

| Participant                 | Join before  | Join after  | Leave before | Leave after |
| --------------------------- | ------------ | ----------- | ------------ | ----------- |
| Muted                       | 0.8–2.5 s    | 0.11–0.16 s | 1.0–2.9 s    | 0.01 s      |
| Microphone on after joining | Not measured | 0.09–0.13 s | Not measured | 0.01 s      |
| Forced mute                 | Not measured | 0.10–0.12 s | Not measured | 0.2–2.7 s   |

The "before" figures come from 8 rounds and the "after" figures from 10. The E2E suite includes a new test that fails without the change. Joins and departures seen from native clients were not measured.

Leaving voice right after joining could take 3 to 5 seconds and return 503. LiveKit removes a participant by itself when signaling ends before media connects, and it leaves a removal request that arrives during that cleanup unanswered. In a probe against LiveKit 1.14.1 the participant was gone within 12 ms while the request still hung. Go now also treats the participant's absence as a completed removal. A new test with 40 quick visits per run failed in 2 of 3 runs before the change. It passed 15 runs, 600 visits, with the race detector after it. `pnpm check:full` then passed twice.

Not run: Windows builds, Android and iOS application builds, `pnpm test:turn`, certificate replacement on a running deployment, physical devices, and query performance measurements. No release gate changed.

## Electron shell removal

The Stage 1 Electron development shell and its smoke test were removed on 2026-12-23. The web client no longer contains the server selection screen that only the shell used. Older records still describe the shell as it was tested.

On top of `a4b2159`, `pnpm check` passed. The web E2E suite passed 30 of 30 tests in Chromium, Firefox and WebKit on a disposable Compose stack. The GPUI client was not rebuilt; only its unsupported-platform compile message changed.

## Evidence format

For each implementation gate, record the source revision, image/package versions, date, environment, steps, observed outcome, and remaining limitations. Use logs or screenshots only when they substantiate the result, and exclude secrets and private message content.

## Functional and authorization scenarios

See the Stage 2 reports for [admission controls](evidence/stage-2-admission.md), [channel management](evidence/stage-2-channels.md), [moderation](evidence/stage-2-moderation.md), [message lifecycle](evidence/stage-2-messages.md), [voice controls](evidence/stage-2-voice.md), and the [GPUI prototype](evidence/stage-2-gpui.md).

| Area          | Required evidence                                                                                                                                                                                                                                                                                                                          |
| ------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Owner setup   | Host-obtained setup token creates one owner; expired/reused tokens and unauthorized setup fail                                                                                                                                                                                                                                             |
| Accounts      | Owner/moderator login, logout, recovery, and revoked sessions behave consistently in Web and all first-release desktop clients                                                                                                                                                                                                             |
| JWT/JWKS      | Valid token accepted; wrong issuer/audience/algorithm, expiry, unknown key rejected; rotation and cache behavior tested                                                                                                                                                                                                                    |
| Guests        | Nickname admission creates stable per-server identity; reopening preserves it; clearing client data cannot recover it by nickname                                                                                                                                                                                                          |
| Invitations   | Closed mode rejects uninvited admission; concurrent redemption respects use limits; expiry/revocation prevent new admission                                                                                                                                                                                                                |
| Open mode     | Address and nickname admit a guest; switching to closed mode changes new-admission behavior                                                                                                                                                                                                                                                |
| Channels      | Owners and moderators can manage and order channels and categories. Permanent deletion is owner-only. Upgrades preserve IDs and history. Archival keeps text history readable, blocks new sends and grants, and revokes voice. Permanent deletion erases stored messages, updates connected clients, and retries incomplete voice cleanup. |
| Roles         | Guests cannot administer; moderators cannot change installation ownership or assign privileged roles                                                                                                                                                                                                                                       |
| Moderation    | Kick, ban, message deletion, and forced mute apply to active WebSocket/media connections and reconnect attempts                                                                                                                                                                                                                            |
| Media grants  | Removed users cannot regain publication by replaying an already-issued grant; actual self-hosted behavior is verified                                                                                                                                                                                                                      |
| Messages      | Persistence precedes acknowledgement; retries do not duplicate; own-message edit/delete and moderator deletion enforced                                                                                                                                                                                                                    |
| Attachments   | Limits, space, and access checks hold; retries do not duplicate; deletion frees the space; image metadata is removed; backup and restore keep files; chat works without the file store                                                                                                                                                     |
| Reactions     | Only the shared list is accepted; a repeated request does not count twice; a reaction does not reject an open edit; archived channels accept no changes; backup and restore keep reactions                                                                                                                                                 |
| Polls         | Limits hold; a retry does not create a second poll; a double press casts one vote; no vote counts after closing; votes do not mark a channel as unread; archived channels accept no votes; backup and restore keep options, voters, and their order                                                                                        |
| History       | Existing history visible to admitted users; pagination remains correct while new messages arrive; retention removes eligible bodies                                                                                                                                                                                                        |
| Search        | Results respect channel access and leave out deleted messages; a result opens with its neighbours and the live history stays intact; nothing in an opened result counts as read before the newest message; queries stay out of URLs, logs, and storage; backup and restore keep search working                                             |
| Voice         | Mute/deafen, speaking state, supported device selection, participant volume, foreground push-to-talk, and switching channels work                                                                                                                                                                                                          |
| Saved servers | Identities remain isolated; switching cannot leave two active voice conversations                                                                                                                                                                                                                                                          |
| Languages     | EN/PL parity, locale persistence, translated errors, keyboard labels, and landing locale routes verified                                                                                                                                                                                                                                   |

The [channel administration verification](evidence/stage-2-channels.md#administration-review-fixes) records the owner-only deletion and connected Web checks, the Go and LiveKit cleanup retry, and the shared mobile regression tests for deletion of the open or last text channel. The [moderation verification](evidence/stage-2-moderation.md#staff-sign-in-from-the-web-guest-profile) records guest-to-staff sign-in and the effective role shown after provisioning. The [administration follow-up](plans/stages-0-4.md#channel-and-moderator-administration-follow-up) tracks platform acceptance of the updated controls.

## Capacity gate

Prepare 100 persisted participant records, including test privileged accounts. Exercise 30 concurrent online participants and 20 voice participants across at least two channels with no more than 10 participants in each tested channel. Include text sends, joins/leaves, and reconnects while voice is active.

Implementation default: a 30-minute sustained run after warm-up, plus repeated join/leave cycles. Record host CPU, memory, disk, bandwidth, runtime versions, network conditions, and baseline idle usage. Measure text acknowledgement delay, voice connection time, packet loss, jitter, reconnect outcomes, and resource growth.

Required outcomes: no crash or out-of-memory event, no lost acknowledged messages, no duplicated committed sends, no unauthorized access/publication, and recovery after the tested short interruptions. Real-device listeners must confirm usable conversation; synthetic load alone does not establish audio quality.

Before executing the acceptance run, set quantitative latency/reconnect/resource thresholds using Stage 1 measurements on the declared environment. Record them before seeing the final run results. There is no approved universal capacity or latency claim yet.

## Recovery and operations

- Restore both databases and identity/signing material onto a clean host; verify owner login, existing guest identity, message history, roles, and voice admission.
- Execute the documented manual update from a previous test version; verify data and account continuity.
- Simulate a migration/update failure and execute the documented restore procedure. Confirm the stated recovery point and possible loss since backup.
- Interrupt each service separately. Confirm truthful client status, reconnect behavior, and defined AUTH-outage behavior.
- Test expired TLS material and unreachable JWKS/media endpoints as controlled failure cases. The client must report a meaningful error without accepting invalid credentials or certificates.
- Confirm backup files and diagnostic exports are not anonymously accessible. Ensure logs/exports omit tokens, passwords, and message bodies.

## Platform matrix

At Stage 0, populate exact versions, CPU architectures, and available test devices. At Stage 4, every claimed platform needs recorded evidence.

| Surface                                   | Required checks                                                                                                |
| ----------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| Desktop Web: Chrome/Edge, Firefox, Safari | Joining, accounts, chat, foreground voice, permissions, reconnect, EN/PL                                       |
| iPhone/iPad Safari                        | Responsive layouts, touch controls, keyboard behavior, foreground chat/voice, microphone permissions           |
| Android phone/tablet Chrome               | Same mobile scenarios, including real microphone and output routing behavior                                   |
| GPUI on Windows                           | Clean install, per-server credentials, microphone, recovery, keyboard navigation, EN/PL, updates and uninstall |
| GPUI on Linux                             | Same desktop scenarios on supported distributions and desktop sessions, with package and audio routing checks  |

Foreground push-to-talk is the release baseline. macOS, Windows, and Linux under X11 also offer a key that works in other apps; the [P3 record](evidence/review-p3-2026-12-23.md) lists where it was tested. Record mobile background audio separately. The first release targets mobile voice while the page is active.

## Desktop acceptance

- See the [Stage 4 desktop test record](evidence/stage-4-desktop.md), the [Blaze evaluation](evidence/stage-4-blaze.md), and the [naming audit follow-up](evidence/stage-4-naming.md).
- At Stage 2, record GPUI and Rust versions, OS and architecture, and Windows native session and origin handling. Verify a real two-way call through the Go signaling endpoint between Windows GPUI and macOS Web. Check the Linux layout and rendering under X11 using Xvfb. Linux physical-device and audio acceptance belongs to Stage 4.
- At Stage 4, validate the installed GPUI packages on Windows and Linux against the same server contract as Web. Verify foreground push-to-talk, microphone permission denial and recovery, device selection where supported, direct media and TURN/TLS, reconnect, and moderation during a call.
- Compare the same screens and states in GPUI and Web at matched viewport sizes and display scaling. Verify layout, typography, colors, icons, keyboard navigation, and responsive behavior as part of the Stage 4 desktop gate.
- Switch between two saved servers and restart each app. Verify that credentials and participant identities stay isolated and that the previous voice session closes. Exercise the documented sign-in or rejoin path from Stage 1 development builds and verify any claimed guest identity preservation.

## First private release checklist

- [ ] Stages 0–3 have evidence for all mandatory gates.
- [ ] GPUI packages on Windows and Linux pass desktop acceptance. Required Web/device combinations have been tested.
- [ ] Core conversation has been tested with real participants, not only simulated media.
- [ ] Installation, upgrade, backup, and restore instructions match the delivered artifacts.
- [ ] EN and PL are complete for the application and landing.
- [ ] Known limits, signing status, supported versions, and performance environment are published with the private release.
- [ ] No claim of E2EE, guaranteed anonymous-ban enforcement, unlimited scalability, or guaranteed mobile background voice is made.

## Native mobile acceptance

Stage 6 clients build for Android and iPhone/iPad and have emulator and simulator evidence. The [mobile acceptance matrix](plans/stage-6-mobile-plan.md#acceptance) defines Android and iOS checks against the existing server. The [mobile verification record](evidence/stage-6-mobile.md) tracks emulator and simulator results separately from real-device audio, background behavior and signing checks.

## Native macOS acceptance

Stage 7 has Apple Silicon build, session restoration, chat, and muted voice-join evidence. Physical two-way audio and clean-machine Gatekeeper installation remain open. See the [Stage 7 verification record](evidence/stage-7-macos.md).

## Terminal client acceptance

The [Stage 8 verification record](evidence/stage-8-terminal.md) tracks results against this matrix. Record the OS, architecture, terminal, credential store, audio devices, server revision, and client build for each macOS, Linux, and Windows run.

The `1395299` development build passed a Windows 11 x64 runtime smoke test on 2026-11-26. Physical audio and clean-machine installation still need Windows acceptance evidence. The dependency refresh below covers a separate test run.

| Area               | Required evidence                                                                                                                                                                                                                                                                                                      |
| ------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Session            | Open and invitation-only admission work. Restart restores the guest identity. Credentials remain scoped by origin. An unavailable vault produces an explicit temporary-session option.                                                                                                                                 |
| Chat               | Exchange plain-text messages with an existing client. Retry an uncertain send without duplication. Load older history and reconcile edits, deletions, and retention after reconnect. Archived channels stay read-only.                                                                                                 |
| Voice              | Join muted, unmute explicitly, and confirm audible speech in both directions with physical microphones. Verify that leave, room switching, and graceful exit end capture and release the old grant.                                                                                                                    |
| Authorization      | Server checks still apply to channel access, kicks, bans, forced mute, and voice grants. Verify guests have no staff controls, moderators cannot delete channels or assign roles, and owner role and channel actions use the expected targets. Message editing and message deletion remain outside the terminal scope. |
| Terminal and build | Build with locked dependencies and install on a clean target. Check keyboard navigation, resize, EN/PL copy, and terminal restoration after exit and interruption.                                                                                                                                                     |

## Client interface acceptance

**In progress.** See the [phase records](evidence/client-ui.md). Follow the [client interface plan](plans/client-ui-plan.md#platform-work-and-acceptance) and [evidence format](#evidence-format). Link implementation results here by phase and platform. Keep current release gates and historical results separate.
