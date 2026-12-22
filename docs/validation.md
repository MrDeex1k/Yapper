# Validation and release evidence

Stages 0 through 3 have passed their scoped acceptance gates. The maintainer closed Stage 4 on 2026-11-24. The first-release client targets are GPUI on Windows and Linux and Web on supported browsers. The [desktop verification record](evidence/stage-4-desktop.md) and checklist below distinguish recorded results from outstanding release checks. See the [Stage 0 evidence](evidence/stage-0.md), the [Stage 1 acceptance record](evidence/stage-1.md#acceptance-run--2026-11-21), and the [Stage 2 acceptance record](evidence/stage-2-acceptance.md).

The [Stage 3 verification record](evidence/stage-3-automated.md#stage-3-implementation-verification) documents the local operational drills and capacity measurements. The maintainer confirmed the Windows GPUI and macOS Web [conversation during load](evidence/stage-3-automated.md#physical-acceptance-under-load).

The [2026-11-21 dependency refresh](evidence/dependency-refresh-2026-11-21.md) records the versions and compatibility exceptions verified in that run. Consult the manifests and lockfiles for current pins. Prior results are in the [2026-10-17 report](evidence/dependency-refresh-2026-10-17.md) and [2026-10-06 report](evidence/dependency-refresh-2026-10-06.md).

Stage 7.5 recorded Go and Rust analysis and repeatable Web smoke results. Linux arm64 ran all three browser projects. See the [verification record](evidence/stage-7-5-verification.md) for platform and coverage limits.

The [Go server concurrency follow-up](evidence/go-server-concurrency.md) records voice recovery and moderation regressions, PostgreSQL query counts, and a local before-and-after capacity run.

The [PostgreSQL 19 chat follow-up](evidence/postgresql-19-chat.md) records retry regression tests, history query plans, and a disposable retention and space-recovery measurement.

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
| History       | Existing history visible to admitted users; pagination remains correct while new messages arrive; retention removes eligible bodies                                                                                                                                                                                                        |
| Voice         | Mute/deafen, speaking state, supported device selection, participant volume, foreground push-to-talk, and switching channels work                                                                                                                                                                                                          |
| Saved servers | Identities remain isolated; switching cannot leave two active voice conversations                                                                                                                                                                                                                                                          |
| Languages     | EN/PL parity, locale persistence, translated errors, keyboard labels, and landing locale routes verified                                                                                                                                                                                                                                   |

The [channel administration verification](evidence/stage-2-channels.md#administration-review-fixes) records the owner-only deletion and connected Web checks, the Go and LiveKit cleanup retry, and the shared mobile regression tests for deletion of the open or last text channel. The [moderation verification](evidence/stage-2-moderation.md#staff-sign-in-from-the-web-guest-profile) records guest-to-staff sign-in and the effective role shown after provisioning. The [administration follow-up](implementation-plan.md#channel-and-moderator-administration-follow-up) tracks platform acceptance of the updated controls.

## Contextual server management

| Surface                    | Local evidence                                                                                                                                                                                                                                                                                                                                     |
| -------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Go, PostgreSQL and LiveKit | `go test -race ./...` passed with disposable PostgreSQL 19 and LiveKit 1.13.11. The store test covers role search, guest exclusion, moderator catalog access and demotion. The media test verifies removal of the selected LiveKit grant, rejection of automatic recovery, successful manual rejoin and a stale action against the previous grant. |
| Web and Electron           | `pnpm check` passed, including lint, generated API types, Web tests and the Electron renderer build. The Web unit suite passed 22 tests. React Doctor reported no findings in the changed React files.                                                                                                                                             |
| Android                    | `:android:compileDebugKotlin` and `:shared:allTests` passed.                                                                                                                                                                                                                                                                                       |
| iOS/iPadOS and macOS       | The arm64 iOS Simulator and macOS Debug builds passed.                                                                                                                                                                                                                                                                                             |
| Linux GPUI                 | 11 Rust tests and Clippy with warnings denied passed. The optional end-to-end voice test requires an invitation to a disposable installation and was skipped in the Rust suite.                                                                                                                                                                    |
| macOS terminal             | `cargo check --locked` passed on arm64.                                                                                                                                                                                                                                                                                                            |
| Linux terminal             | 11 Rust tests and Clippy with warnings denied passed. Shortcut tests confirm that the new Shift+F9 default preserves earlier F9 bindings.                                                                                                                                                                                                          |

Platform acceptance still needs interactive keyboard, touch, and role-action checks in the clients, a Windows GPUI build and run, and a linked macOS terminal build and run, and a Windows terminal build and run. The LiveKit test exercises real signaling and removal. It does not exercise physical two-way audio.

### Contextual administration review fixes

- All 24 Web acceptance checks passed against a disposable PostgreSQL and LiveKit fixture. Chromium and WebKit passed on macOS. Firefox passed in the pinned Linux browser image after the bundled macOS browser failed to open its profile. The scenarios cover category moves, draft preservation, focus after Back, archiving and deletion, role changes, and updates to an open audit after voice removal.
- `pnpm check` passed. React Doctor reported no findings in the changed React files.
- Android compilation, the shared Gradle suite, and Debug builds for the arm64 iOS Simulator and macOS passed. The shared test checks both values of the voice removal response.
- Linux GPUI and terminal each passed 11 unit tests and Clippy with warnings denied. Windows builds and interactive native UI checks remain open.

### CodeRabbit follow-up

- All 27 Web acceptance checks passed across Chromium and WebKit on macOS and Firefox in the Linux browser image. The new regression covers a participant lookup failure, a visible force-mute confirmation, and opening moderation for a banned author from their message.
- `pnpm check` passed. React Doctor reported no findings in the changed React files.
- Linux GPUI and terminal each passed 11 unit tests and Clippy with warnings denied. The optional GPUI voice test was skipped. The arm64 macOS Debug build passed. Interactive native checks, including keyboard focus with a physical microphone and Windows client behavior, remain open.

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

### Post-quantum transport and recovery

- On a disposable Linux arm64 Compose installation, Caddy negotiated TLS 1.3 with `X25519MLKEM768` using a trusted fixture CA. The hybrid-only listener rejected X25519-only TLS 1.3 and TLS 1.2. The HTTPS smoke exercised owner and staff login, WSS authorization changes, durable message history, and gated LiveKit signaling and Room Service. The baseline loopback HTTP smoke also passed.
- PostgreSQL reported TLS 1.3 for both application roles with `X25519MLKEM768` as its sole enabled group and rejected plaintext TCP. The LiveKit control listener was unreachable in plaintext across the Compose bridge. The diagnostics client rejected the LiveKit TLS proxy without the fixture CA.
- With `age` 1.3.0 and a hybrid recipient, the backup destination contained ciphertext only. Unseal rejected a damaged database ciphertext and removed partial decrypted output. Restoring both databases in a fresh Compose project preserved a guest identity and its committed message.
- On Linux arm64 with Rust 1.100.0 and the checksum-verified WebRTC SDK, GPUI and terminal both passed formatting, Clippy, and 11 unit tests each. The separate GPUI integration test used the hybrid-only ingress to admit a guest, connect to a LiveKit room, and release the grant on the restored installation. Windows and macOS package and handshake checks remain open.
- Repository lint and format checks, AUTH and script type checks, the AUTH unit suite, and `go test ./...` passed. The existing TURN deployment test passed, and the combined TURN, PQC and internal TLS overlays passed Compose validation. Raspberry Pi deployment, physical client handshakes and audio, and hybrid negotiation on TURN/TLS and WebRTC media remain unverified.
- PR #43 review follow-up verification (macOS arm64 host with OrbStack Docker 29.8.2 / Compose v5.5.0, Node 26.10.0, `golang:1.27.4` container):
  - Reproduced the `livekit-tls` shared-namespace stranding hypothesis on a disposable Compose stack: killing and restarting `livekit` alone left `livekit-tls` in the detached network namespace (`ECONNREFUSED` on `https://livekit:9443/`). Verified the namespace-detachment watchdog in `compose.internal-tls.yaml`: after `livekit` SIGKILL and restart without touching `livekit-tls`, `livekit-tls` automatically exited, reattached to LiveKit's new namespace via `restart: unless-stopped`, and restored `200 OK` on `https://livekit:9443/` while keeping `http://livekit:7880/` refused. Combined TURN, PQC, and internal TLS overlays passed `docker compose config --quiet`.
  - Ran `scripts/test-containers.ts --verify-internal-tls` against a disposable `compose.smoke.yaml` + `compose.internal-tls.yaml` stack: verified LiveKit protobuf `JoinResponse` room/identity decoding and `voice/leave`, hybrid-only `X25519MLKEM768` acceptance and `X25519`/TLS 1.2/untrusted-CA/plaintext rejection on `server:8080`, `auth:3001`, and `livekit:9443`, plaintext `livekit:7880` refusal, PostgreSQL TCP `sslmode=disable` and untrusted-CA rejection, `pg_stat_ssl` (`t|TLSv1.3`), `SHOW ssl_groups` (`X25519MLKEM768`), and `scripts/operations.ts diagnostics --smoke --internal-tls`.
  - Verified bidirectional `scripts/operations.ts` `sourceConfiguration` PQC mount mismatch rejection on a disposable Compose project before services are quiesced, and verified bounded `age` failure classification and redaction with stubbed stderr and missing-binary checks.
  - Passed `tsc -p tsconfig.scripts.json`, `oxlint --deny-warnings .`, `bun fmt --flavor oxfmt --check .`, and `go vet ./... && go test -race ./cmd/... ./internal/httpapi/... ./internal/identity/...` (including new `TestLoadHTTPServerTLS` cases in `server/cmd/yapper/main_test.go`).
  - Before committing, reran `pnpm lint`, `pnpm format:check`, `pnpm typecheck:scripts`, and, with Go 1.27.4, `gofmt` checks on the changed files, `go vet ./...`, and `go test -race ./...`. Reran the full disposable smoke with `--verify-internal-tls` after tightening plaintext response checks on Go, AUTH, and the LiveKit TLS proxy. All passed.
  - Second PR #43 review follow-up (same host, Node 24.20.0, disposable Compose projects):
    - LiveKit process supervisor in `compose.internal-tls.yaml`: a single SIGKILL of `livekit-server` and a crash loop (observed backoff 1s, 2s, 4s) left the container `RestartCount` at 0 and `livekit-tls` untouched. `https://livekit:9443/` returned `200 OK` after recovery, and `http://livekit:7880/` stayed refused. `docker stop` exited 0 without waiting for the kill timeout. After `docker start` and `docker restart` of `livekit`, the proxy watchdog reattached and TLS returned `200 OK`. A separate disposable reproduction confirmed that without the supervisor, a failed restart-policy start of the sidecar against a restarting namespace owner leaves the sidecar stopped.
    - `scripts/test-containers.ts --verify-internal-tls` passed with the stricter assertions: LiveKit `JoinResponse` room equal to the voice channel ID, classical-only `X25519`, `P-256`, `P-384`, and `P-521` each refused with a handshake-failure alert on all three TLS services, PostgreSQL `verify-full` with an unrelated CA refused with `certificate verify failed`, and the events ticket issued immediately before use. After `docker compose restart`, `--verify-persistence --verify-internal-tls` also passed.
    - `scripts/operations.ts backup` rejected internal-TLS PostgreSQL with the base profile selected and base PostgreSQL with the internal TLS profile selected. Matching profiles produced backups. One base/base backup reported a transient `Operator command failed` that did not recur in three retries, with either the changed or the previous code.
    - With a slow stub in place of `age`, SIGINT and SIGTERM during `unseal-backup` and encrypted `backup` exited with 130 and 143, left no decrypted destination or temporary plaintext directory, and resumed paused services. The previous code left a decrypted `.env` after SIGTERM during unseal.
    - `pnpm typecheck:scripts`, `pnpm lint`, `pnpm format`, and `pnpm format:check` passed. Real `age` encryption was not executed on this host.
  - Unverified in this follow-up run: `cargo fmt`/`clippy`/`test` for `apps/desktop-gpui` and `apps/terminal` (`cargo`/`rustc` not installed on this host), live `age` 1.3.0 binary execution (`age` not installed on this host), `pnpm test:turn` runtime execution, actual TURN/TLS and WebRTC audio, and Raspberry Pi / Windows / Linux native client runs.

## Platform matrix

At Stage 0, populate exact versions, CPU architectures, and available test devices. At Stage 4, every claimed platform needs recorded evidence.

| Surface                                   | Required checks                                                                                                |
| ----------------------------------------- | -------------------------------------------------------------------------------------------------------------- |
| Desktop Web: Chrome/Edge, Firefox, Safari | Joining, accounts, chat, foreground voice, permissions, reconnect, EN/PL                                       |
| iPhone/iPad Safari                        | Responsive layouts, touch controls, keyboard behavior, foreground chat/voice, microphone permissions           |
| Android phone/tablet Chrome               | Same mobile scenarios, including real microphone and output routing behavior                                   |
| GPUI on Windows                           | Clean install, per-server credentials, microphone, recovery, keyboard navigation, EN/PL, updates and uninstall |
| GPUI on Linux                             | Same desktop scenarios on supported distributions and desktop sessions, with package and audio routing checks  |

Record global desktop push-to-talk and mobile background audio separately. Foreground push-to-talk is the release baseline. Document which platforms support global push-to-talk and surface audio output selection limitations in the client. The first release targets mobile voice while the page is active.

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

Stage 6 clients build for Android and iPhone/iPad and have emulator and simulator evidence. The [mobile acceptance matrix](stage-6-mobile-plan.md#acceptance) defines Android and iOS checks against the existing server. The [mobile verification record](evidence/stage-6-mobile.md) tracks emulator and simulator results separately from real-device audio, background behavior and signing checks.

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

## Conversation feedback follow-up

The `feat/refine-conversation-experience` branch adds an optional microphone setting for manual voice joins. Web, GPUI, macOS, Android, and iOS store the preference locally. The default remains muted, and reconnects do not use the preference. A microphone that was on returns after a short network gap whatever the preference says. The terminal retains explicit microphone activation. Android requires the existing microphone permission to be granted before the preference can activate capture.

| Client          | Local verification on the Apple Silicon MacBook                                                                                                                                                                                                                                                                                                                       |
| --------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Web             | Visually checked the server settings gear and owner channel context menu in Chromium. Passed 20 unit tests, type checking, build, and five Chromium scenarios against disposable Compose services. The scenarios covered contextual editing, archive, chat, and muted voice joins. The microphone preference has a regression test for reload and media reconnection. |
| GPUI            | In a Linux ARM64 container, passed ten unit tests, Clippy with warnings denied, and the native LiveKit admission and release smoke test using the committed lockfile. An Xvfb GUI run covered guest admission, chat, muted join and leave, saved microphone auto-enable on the next join, and the green speaking dot with synthetic audio through PulseAudio.         |
| SwiftUI macOS   | Built the Apple Silicon app. The native smoke runner passed guest admission, chat create/edit/delete, and session restoration against the local services.                                                                                                                                                                                                             |
| iOS and Android | Built the ARM64 iOS simulator app and Android debug APK. Passed the shared Kotlin simulator test task. The iPhone simulator and Pixel emulator joined the same local voice channel, showed one another as muted, and displayed the microphone preference.                                                                                                             |
| Terminal        | Passed 11 Rust tests and Clippy with warnings denied on macOS. A PTY session verified Polish guest admission, the green connected indicator, and exit via Ctrl+C.                                                                                                                                                                                                     |

At the GPUI window's default 1200 × 800 size, the sidebar voice footer clips the microphone status text beside the call controls. The microphone button and participant status dot are visible.

PC-Jakub appeared online in Tailscale, but SSH to TCP port 22 timed out from the MacBook, Raspberry Pi, and Proxmox. Windows runtime and physical two-way audio verification remain open. Simulator and browser smoke runs do not measure speaker-indicator latency, background noise reduction, or audible cue playback on physical devices.

## Dependency refresh on 2026-11-28

The refresh covers pnpm and npm packages, Go modules, both Cargo lockfiles, Gradle and Android libraries, and the LiveKit Swift package. Go LiveKit SDK 2.20.1 builds with upstream Pion WebRTC and ICE. The Rust clients share the ring TLS provider across Reqwest and LiveKit. Android dependencies require compile SDK 37.1. The PostgreSQL 19.0 image digest was verified for Linux ARM64 and AMD64.

The TypeScript versions for the API and landing packages satisfy their tools' peer ranges. GPUI Component 0.5.1 matches the application framework. Later releases depend on `gpui-pre`. Cargo resolves `tokio-tungstenite` 0.29 for the LiveKit transport, and the Linux GPUI build uses the compatible `libc` and `mio` pins documented in the client README.

- The pnpm frozen install, peer check, and `pnpm check` passed. Freshly built AUTH, Go, and ingress images passed all five Chromium scenarios on a disposable Compose installation. The Electron smoke test passed guest join and session restoration on macOS.
- Go module verification, vet, and race tests passed. Linux ARM64 GPUI passed rustfmt, 11 unit tests, Clippy, and its LiveKit signaling smoke test. macOS Terminal passed rustfmt, 11 unit tests, Clippy, a debug build, and the PTY smoke test against the same local stack.
- The Android debug build and Kotlin Multiplatform iOS simulator tests passed on the MacBook with JDK 25.0.2. The iOS ARM64 simulator build and the macOS ARM64 build passed with Xcode 27.2. `pnpm test:turn` verified TLS routing, trusted certificate handling, and an authenticated relay.

The native Windows runtime and physical-device audio were outside this verification run.

## Dependency refresh on 2026-12-14

The [dependency refresh record](evidence/dependency-refresh-2026-12-14.md) lists updated npm, Go, Rust, mobile, toolchain, and Docker inputs, executed checks, compatibility pins, and platform limits. This maintenance does not close outstanding native-client or physical-audio acceptance gates.

## Dependency refresh on 2026-12-22

The [dependency refresh record](evidence/dependency-refresh-2026-12-22.md) lists updated inputs, the move to `bun lint` and `bun check`, executed checks, compatibility pins, and what was not run.

## Repository review fixes on 2026-12-22

The [P0 review record](evidence/review-p0-2026-12-22.md) lists the reliability fixes, the checks that ran, and what remains unverified. The [P1 review record](evidence/review-p1-2026-12-22.md) does the same for connection, chat, startup, and maintenance improvements. The [external review follow-up](evidence/review-followup-2026-12-22.md) covers drafts, password reset records, checks during maintenance, and session checks. The [P2 and P3 record](evidence/review-p2-2026-12-22.md) covers the completed packages of later improvements.
