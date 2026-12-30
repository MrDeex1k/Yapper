# Implementation plan

**Stages 0–4 are closed and Stage 5 is deferred. Stages 6 and 7 have working native clients with acceptance checks open. Stage 7.5 tooling is in place. Stage 8 has a terminal client with platform acceptance open.** See [Validation](validation.md) for recorded results and outstanding checks.

Stages use completion gates rather than dates. Stage 6 can proceed while Stage 5 is deferred. Retain stage numbers so existing records remain traceable. The deliverables and gates of the closed stages are in [Stages 0–4](plans/stages-0-4.md).

## Stage 5 — Stabilization

**Status: deferred.** Private-group feedback, release-blocking defect triage, and the Web runtime benchmark remain available when this stage resumes.

Collect deliberately shared feedback from the first group. Prioritize data loss, joining failures, audio defects, resource growth, and upgrade/restore failures. Maintain no automatic external telemetry.

The [Stage 2 TanStack Redact benchmark](evidence/stage-2-redact.md) measured a smaller Web bundle and a faster cold start. Repeat the comparison after measuring deferred loading of LiveKit. Verify physical-device voice behavior and compatibility across supported Web browsers before deciding whether to adopt the alternate runtime.

**Completion gate:** the agreed core flows are used successfully by the group; release-blocking defects are resolved and repeatable regression checks cover fixes. Explicitly review readiness before expanding platform count.

## Stage 6 — Native mobile clients

**Status: Android and iPhone/iPad clients are implemented, with physical-device and distribution acceptance pending.** The shared Kotlin Multiplatform module handles client logic and server API integration. Android uses Jetpack Compose and the Apple client uses SwiftUI. Windows at least 760 dp wide on Android or 760 points wide on iOS and iPadOS show the channel list next to chat. Narrower windows use a collapsible channel list.

Guest admission, chat, muted voice joins, and tablet layouts were exercised on Android emulators and Apple simulators. Physical two-way audio and lifecycle checks remain open. See the [mobile plan](plans/stage-6-mobile-plan.md) and [verification record](evidence/stage-6-mobile.md).

**Completion gate:** shared API conformance and core product scenarios pass, together with real-device background-call and OS interruption tests. Platform-specific service dependencies and limits are documented.

## Stage 7 — Native macOS client

**Status: native client implemented, with physical audio, accessibility, and distribution acceptance pending.** The first target is macOS 26 or later on Apple Silicon. The desktop application uses SwiftUI, Foundation networking, Keychain and the LiveKit Swift SDK. Mobile keeps its Kotlin Multiplatform client. The Mac target shares Swift presentation and audio code with iOS. See the [Mac build and Web transition](../apps/apple/README.md) and [verification record](evidence/stage-7-macos.md).

**Completion gate:** verify core scenarios, media behavior, package installation, and the documented transition from Web.

## Stage 7.5 — Go and Rust verification

**Status: tooling implemented and baseline checks recorded.** The local Go checks use goleak, Staticcheck, and go-critic. The production microphone policy used by GPUI has results from cargo-geiger, Miri, cargo-mutants, and Kani. The [Flashwright suite](development.md#web-end-to-end-tests) passed in Chromium, Firefox, and WebKit on Linux arm64. Windows Rust verification remains open.

**Completion gate:** run the Go race suite and analysis, exercise each Rust tool on the production policy crate, and verify the Web scenarios in Chromium, Firefox, and WebKit. Record scope and results in the [Stage 7.5 verification record](evidence/stage-7-5-verification.md).

## Stage 8 — Rust terminal client

**Status: client implemented, with platform and physical audio acceptance open.** The Rust/Ratatui client targets macOS, Linux, and Windows. Users can read and send text messages in accessible text channels, save the files of messages, and join or leave voice channels for two-way audio. The terminal client also supports staff channel and voice actions and owner role management. Message editing and message deletion remain outside its scope.

See the [terminal build instructions](../apps/terminal/README.md), [Stage 8 plan](plans/stage-8-terminal-plan.md), and [verification record](evidence/stage-8-terminal.md).

**Completion gate:** the [terminal acceptance checks](validation.md#terminal-client-acceptance) pass on macOS, Linux, and Windows against the existing protocol and authorization contracts.

## Post-quantum transport and recovery follow-up

The [operator profiles](operations.md#post-quantum-transport) provide hybrid-only public HTTPS/WSS, authenticated hybrid TLS across the Compose network, and an encrypted backup option for off-host storage. The Rust desktop and terminal clients prefer hybrid TLS. The [verification record](evidence/post-quantum.md) tracks tested flows and platform coverage.

The remaining work includes validating the profiles on deployment hosts and supported clients, checking TURN/TLS and WebRTC independently, and migrating authentication signatures when the issuer and verifier support the chosen format. Live database storage encryption remains a deployment concern.

## Attachments

**Status: implemented, with platform acceptance open.** Web, GPUI, Android, iOS, and macOS send and show files. The terminal lists and saves them. RustFS or an external S3 service holds the contents, and backups include them. See the [design](plans/attachments-plan.md) and the [verification record](evidence/attachments.md), which lists what was not verified.

## Reactions

**Status: implemented, with platform acceptance open.** Web, GPUI, Android, iOS, and macOS add and show reactions. The terminal shows them. See the [design](plans/reactions-plan.md) and the [verification record](evidence/reactions.md), which lists what was not verified.

## Client interface improvements

**Status: in progress.** The [cross-platform UI plan](plans/client-ui-plan.md) covers call controls, conversation layout, mobile navigation, accessibility and optional appearance preferences. Track [acceptance](validation.md#client-interface-acceptance) separately for each client.

## Message search

**Status: implemented on `feat/message-search`, with platform acceptance open.** Every client searches message text and file names and opens the conversation at the found message. See the [design and plan](plans/message-search-plan.md) and the [verification record](evidence/message-search.md), which lists what was not verified.

## Polls

**Status: implemented on `feat/polls`, with platform acceptance open.** Every client shows polls and votes in them. All clients except the terminal also create and close them. A poll shows the total number of votes and who voted for which option. People can choose several options and change their votes, and a poll has no expiry date. See the [design and plan](plans/polls-plan.md) and the [verification record](evidence/polls.md), which lists what was not verified.

## Later feature backlog

Direct messages, screen sharing, camera, custom roles, account linking, optional Google login, and wider hosting topologies remain candidates. Order them using feedback when stabilization resumes.
