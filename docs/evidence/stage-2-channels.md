# Stage 2 channel management evidence

Verified locally on macOS arm64 with the Stage 2 dependency baseline, Go 1.27.4, PostgreSQL 19 and LiveKit 1.13.11. The channel-management revision is `783024e` on `feat/stage-2-community`.

- Owners can create, rename and order categories and text/voice channels. Channel order is relative to channels of the same type and category. Connected clients refresh the catalog on the version 1 WebSocket event and when reconnecting.
- PostgreSQL integration exercised migration with populated default channels, owner-only mutations, category and channel reorder, preserved message IDs and history after archival, denied writes and voice grants after archival, and revocation of an existing media grant. Archived text channels are read-only. Archived voice channels are removed from voice navigation.
- The WebSocket integration observed `catalog.changed` on an active guest socket. Real LiveKit signaling and RoomService in the [moderation integration run](stage-2-moderation.md) verified that archiving closed an active voice session.
- The container smoke exercised catalog mutations through Caddy. Repository format, lint, generated contract, type, test and build checks passed. React Doctor reported 100/100 for the channel changes.
- The English and Polish client panel shares the existing Web/Electron renderer. A manual responsive and keyboard walkthrough and live two-device voice archival remain platform acceptance work.

## Web channel editor forms

The Stage 2 editor uses React Hook Form 7.92.0 with Zod 4.6.7 and `@hookform/resolvers` 7.0.7 for creating and editing channels. Go remains authoritative for writes. The resolver pin satisfies the repository's minimum release age at implementation time.

- Three schema tests verified trimming, the Unicode length limit, control characters, channel kinds, and allowed category ID formats. All 11 Web tests and `pnpm check` passed.
- Playwright in Chromium on macOS verified localized field errors and validation focus without a write, real voice-channel creation, rename, category reassignment and archival through the Stage 2 Compose ingress. A simulated `503` preserved the draft and a real retry succeeded.
- At a 390-pixel viewport, the discard confirmation fit the page. Keeping the draft returned focus to the channel selector, confirming discarded the draft, and switching after a successful save skipped confirmation. This browser check used mobile viewport emulation.
- React Doctor reported 76/100 and six pre-existing warnings, down from seven. The Vite entry bundle grew from 294.32 kB to 331.46 kB gzip in the local build and retains its chunk-size warning.

## Web archive confirmation

The archive action opens a dialog above the scrollable channel settings. It explains the effect for the selected channel type, shows progress and errors, and keeps the confirmation open after a failed request so owners can retry.

- `pnpm check` passed, including format, Oxlint with `@shadcn/lint`, API contract, type, test and build checks. React Doctor found no diagnostics in the two changed components. Its score endpoint was unavailable.
- All 10 Flashwright scenarios passed in Chromium and WebKit on macOS arm64 against disposable Compose services from `1304b81` serving the updated Web build. At 390 × 640, the archive dialog stayed inside the viewport, focused Cancel, restored focus on Escape without sending a request, and showed progress and an injected HTTP 503. A confirmed retry received HTTP 200 and refreshed the archived status.
- Firefox and physical mobile browsers were outside this run. The active voice revocation and read-only text history checks are recorded above.

## Permanent deletion and archive follow-up

- `pnpm check` passed, including format, Oxlint with `@shadcn/lint`, generated API consistency, type, test and build checks. React Doctor reported no diagnostics for the changed Web components. Its score endpoint was unavailable.
- The Go race suite passed against disposable PostgreSQL 19 and LiveKit 1.13.11. It exercised owner-only deletion, retries, removal of active and redacted messages, preservation of audit metadata, migration with an existing pending voice removal, rejection of new grants, and active LiveKit removal on archive and deletion.
- All 14 Flashwright scenarios passed in Chromium and WebKit on macOS arm64. A connected guest kept reading archived text history, lost the composer, and switched to the remaining text channel upon deletion. Cancel preserved the channel, a guest's delete request returned 403, and the deleted channel's timeline was empty after the owner confirmed. The voice archive dialog also covered an injected failure and successful retry.
- The check used a newly built Go server and Web renderer with the AUTH and ingress images from `1304b81`. Production, Firefox, physical mobile browsers and native administration interfaces were outside this run. The [implementation plan](../implementation-plan.md#channel-and-moderator-administration-follow-up) tracks native parity.

## Administration review fixes

- `pnpm check` passed with 22 Web unit tests. React Doctor reported no diagnostics in the changed scope. Its score endpoint was unavailable.
- The Go race suite passed against disposable PostgreSQL 19 and LiveKit 1.13.11. A RoomService proxy returned HTTP 503 during channel deletion and the first attempt to switch rooms. The old identity remained queued. Reconciliation removed it after recovery and preserved the next grant and its connected LiveKit participant.
- The moderation audit foreign key now has a partial index for non-null message references. The migration ran on the test PostgreSQL instance. Deletion latency was not benchmarked.
- All 14 Chromium and WebKit scenarios passed. Chromium signed in during an active guest call and verified that Web released the original grant under the guest identity. A Web unit test covered the grant response arriving after the account switch. The browser also verified the displayed role when provisioning was retried after a demotion, and the Go test verified a retry for a banned account.
- All 15 shared Kotlin tests passed on the arm64 iOS simulator target, and the Android debug APK built. The shared regression test covers live catalog events for deletion of the open text channel and the last text channel. The Android emulator, physical devices and production were outside this run.
