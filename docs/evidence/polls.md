# Polls verification

Tested on 2026-12-30 and 2026-12-31 on Apple Silicon with macOS 27.3 and containers for Linux arm64. All data and accounts were test fixtures. The [design and plan](../plans/polls-plan.md) describes the behavior.

## Server and operations

| Check              | Observed result                                                                                                                                                                                                                                                                                                              |
| ------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Go tests           | The race-enabled tests passed against PostgreSQL, LiveKit and RustFS: 193 passed, two expected skips. They cover the limits, a retry after votes and closing, a vote that waits while the author closes the poll, unread state, search and retention.                                                                        |
| Backup and restore | A coordinated backup of an installation with an open and a closed poll was verified and restored into empty volumes. `--verify-persistence` found the closed poll with its options, voters and order. The history of the open poll was identical, and it accepted another vote. The archive was not encrypted in this check. |
| Two clients        | The macOS client and the terminal voted for the same option at the same moment. Both votes counted, and both clients showed the same names, order and totals.                                                                                                                                                                |
| Logs               | The server, ingress, AUTH and PostgreSQL logs of the test installation contained none of the questions and options that were searched for.                                                                                                                                                                                   |

## Clients

| Client         | Checked in the running app                                                                                                      | Automated                                                                    |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------- |
| Web            | The browser scenarios create, vote, withdraw and close, also at 390 px.                                                         | Unit tests. Chromium, WebKit and Firefox passed all 16 scenarios             |
| Desktop (GPUI) | Linux arm64 under Xvfb with software rendering, 1200 × 880 and 640 × 600, in Polish and English.                                | rustfmt, Clippy with warnings denied, 80 tests passed                        |
| Android        | Pixel 9 emulator with Android 17, in English: rotation keeps the form, the keyboard leaves the last option visible, large text. | Debug build, lint                                                            |
| iOS            | iPhone 17 simulator with iOS 27.3, in Polish: the form, the on-screen keyboard, large text.                                     | Shared Kotlin tests on the simulator, debug build                            |
| macOS          | An isolated copy of the app, in Polish: the form with the keyboard only, voting and the list of voters.                         | Two native clients against a real server, debug build without Swift warnings |
| Terminal       | macOS at 80 × 24, in Polish, against a real server: the history, the F12 list, voting and withdrawing.                          | rustfmt, Clippy with warnings denied, 72 tests passed                        |

In all graphical clients the checks included a form with two equal options, an option over the limit or an option of 80 letters, and the list of voters. A double click or a double Enter cast one vote in GPUI, macOS, the terminal and the browser scenarios. Closing with the confirmation was checked in Web, GPUI, Android and iOS.

## Final run

`pnpm check:full` passed all seven parts. Its first run found that the container check still expected one message in the history, and that the linter rejected a clock call in the Web client. Both were corrected before the passing run, and the browser scenarios were repeated afterwards.

A review of the whole branch followed. It led to three corrections, each with a test that failed first: a poll discarded on Android, iOS, or macOS no longer lends its request ID to a later identical poll; a form left open in a channel that was archived says why it cannot send; a pasted tab or line break becomes a space in every client. The full check, the client tests and builds, the macOS smoke test and the browser scenarios were repeated afterwards. The running mobile and desktop apps were not driven by hand again. The message about the archived channel has an automated test only in the code shared by Android and iOS.

## Not verified

- GPUI on Windows, on Linux x64, and in a real desktop session with hardware rendering. The terminal on Windows and Linux.
- Physical phones, tablets, Android 8 to 16, and iOS 17 to 26. Android ran only in English and iOS only in Polish.
- Screen readers. The labels were read from the accessibility tree on Android and iOS only.
- The confirmation before closing a poll on macOS, which uses the same code as iOS.
- Rotation on iOS.

## PR 48 follow-up, 2026-12-31

- All seven parts of `pnpm check:full` passed, including Go analysis, 193 race-enabled Go tests with two expected skips, AUTH integration, the API contract and container restart. No schema change was needed for these fixes.
- All 16 Web poll unit tests passed, including the 200/80 code point boundaries and Unicode separators. The poll and channel archival scenarios passed in Chromium, Firefox and WebKit (six runs). Archiving from another session kept the question visible and disabled submission.
- Terminal formatting, Clippy with warnings denied and 73 tests passed. F12 showed the fourth name, a long list scrolled to its last voter, and closed polls kept the totals.
- GPUI formatting passed. All eight poll tests and Clippy with warnings denied passed in a temporary copy with the target guards adjusted for macOS. This does not verify the Linux or Windows builds.
- Android debug build and lint, shared Android host and iOS simulator tests (72 on each), and Xcode debug builds for macOS and iOS Simulator passed. The Android panel dismissal after remote deletion and SwiftUI rendering were not exercised on devices in this pass. The macOS smoke scenario was not rerun.

### Database measurements

A changing vote now takes four SQL statements between BEGIN and COMMIT instead of six. The poll lookup also checks the option, and the mutation advances the revision only when it returns a row. The existing channel lock still covers both operations.

On local PostgreSQL 19.0 in Docker on Apple Silicon, we compared the poll projection with and without recursive JSON null stripping. Go already omits a nil `closedAt` when encoding a message. The fixture had 1,000 messages, 50 polls, 10 options per poll and 100 voters on each option. After ANALYZE, we alternated the two queries four times per case with `EXPLAIN (ANALYZE, BUFFERS, TIMING OFF)`. The first pair warmed the cache.

| Rows selected by sequence | Previous median | New median |
| ------------------------- | --------------: | ---------: |
| 50 ordinary messages      |        0.072 ms |   0.070 ms |
| One poll                  |        0.692 ms |   0.582 ms |
| 50 polls                  |       33.258 ms |  25.756 ms |

These are single-session execution times for the SQL projection. They exclude transport, client rendering and concurrent writers.

## Second follow-up, 2026-12-31

- On Android, iOS and macOS, an answer to a poll or vote of a session that has ended no longer changes the next session. A failed vote can be repeated at once there and in Web. New shared Kotlin tests failed against the previous client and pass now. The macOS client has the same changes without a test of its own.
- The first version of the Web change remembered the last click of every option separately, so a quick choice of one option, then another, then the first again lost the withdrawal. The Chromium poll scenario found it. Web again ignores only two consecutive clicks on the same option, and a unit test covers this.
- In the terminal, a deleted poll leaves no option selected until an arrow key is pressed, so Enter cannot vote in another poll. Page Up and Page Down move by eight rows, as in the history.
- Web marks the option that is too long or repeated. A pasted Windows line break becomes one space in every client that creates polls.
- Editing or deleting a message reads only the fields that the server checks, without the votes of a poll.
- `pnpm check:full` passed all seven parts with 193 Go tests and two expected skips. All 16 browser scenarios passed in Chromium, WebKit and Firefox. The 94 Web unit tests, 74 terminal tests, 80 GPUI tests in a Linux arm64 container, 74 shared Kotlin tests on the iOS simulator, the Android debug build and lint, the macOS and iOS builds, and the macOS smoke test against a real server passed.
- The native apps were not driven by hand in this pass.

## Third follow-up, 2026-12-31

- On Android, iOS and macOS, a late answer to a reaction or an ordinary message of a session that has ended no longer changes the next session. Clearing the text after a failed send gives up that request, so the same text written again is a new message. Sending the unchanged draft again still repeats the request. Two new shared Kotlin tests failed against the previous client and pass now.
- `CommunityFailures.swift` checks the macOS client against a stub: a refused vote repeated at once, late answers after a change of session, and a message written again. All three checks fail against the client from before the follow-ups and pass now.
- On Android, a change of role keeps an unsent poll open. On a Pixel 9 emulator (Android 17), a question stayed in the form after the owner revoked and granted the moderator role, while the message menu lost the option to delete.
- A terminal test checks that the shortcuts are listed in the order of their indexes. It failed with two entries swapped.
- The 76 shared Kotlin tests on the Android host and the iOS simulator, 75 terminal tests, Clippy, the Android debug build and lint, the macOS and iOS builds, and the macOS smoke test against a real server passed. iOS and macOS were not driven by hand.
- GPUI follows the same rule for a cleared message, and a new test failed before the change. Web already dropped the request with an empty text; it now does so when only spaces are left, which a new test covers together with the empty text.
- After this change `pnpm check` passed with 96 Web unit tests, and all 16 browser scenarios passed in Chromium, WebKit and Firefox. GPUI formatting, Clippy and 81 tests passed in a Linux arm64 container. The GPUI window was not driven by hand.

## Vote synchronization and payload size, 2026-12-31

All clients now use the revision returned by the vote request. The regression case starts from revision 1, shows a peer's change at revision 2 and confirms the local vote at revision 3. A withdrawal before revision 3 is visible sends `active: false`. Web also checks that a file dropped on the poll form cannot reach the upload queue. The creation forms and server compare NFC text with matching rules for dotted I and Greek sigma.

The pre-release wire format changed together on the server and all clients. Use matching builds. No database migration is needed. A directory per poll keeps all voter names available offline and avoids a second request or a stale details panel. Each answer references entries from that same snapshot in vote order.

### Measurements

On local PostgreSQL 19.0 in a Linux arm64 container, the fixture contained 1,000 messages, including 50 polls with 10 options and the same 100 voters on every option. After ANALYZE, six alternating pairs of `EXPLAIN (ANALYZE, TIMING OFF)` runs compared the previous projection and the new one. The table shows medians after discarding the first pair. It measures the poll column alone, excluding HTTP, Go decoding and client rendering.

| Selected messages    |  Previous |   Compact |
| -------------------- | --------: | --------: |
| One poll             |  0.556 ms |  0.371 ms |
| 50 polls             | 26.341 ms | 16.959 ms |
| 50 ordinary messages |  0.075 ms |  0.078 ms |

One open poll took 68,233 bytes before and 10,016 bytes after in compact UTF-8 JSON, excluding the message envelope and compression. Expanding the indices reproduced the original ordered voter objects exactly. This case has high overlap. For single choices the directory adds a small overhead.

On a separate loopback installation, five guests voted concurrently for each of ten options in sequence. Each batch ended with an HTTP changes read. All ten reads showed the highest acknowledged revision, five distinct voters and five votes on that option. The first batch took 21.09 ms and the remaining nine took 10.00–12.79 ms each. These local measurements do not predict production latency.

### Checks

- All seven parts of `pnpm check:full` passed, including 194 race-enabled Go tests with two expected skips, the 47-operation API contract, and persistence after a container restart. `pnpm check` passed again after extending the Web regression to cover a later vote on another device.
- All 99 Web unit tests passed, including the two review regressions. The two targeted browser scenarios passed in Chromium, Firefox and WebKit. All 48 runs of the full browser suite then passed on the final server.
- Terminal on macOS passed 76 tests. GPUI on Linux arm64 passed 81 tests with one ignored. Both passed Clippy with warnings denied.
- Shared Kotlin passed 76 tests on each of Android host and iOS Simulator. Android debug build and lint and both Xcode debug builds passed. The macOS stub passed four scenarios including the intermediate revision. Two macOS clients also passed the live smoke test.
- The native archive notice and button were compiled but not exercised interactively. Windows, physical devices, screen readers and backup restoration were not rechecked.

## Focus after archiving, 2027-01-01

- Closing the Web poll form in an archived channel moved focus to the oldest loaded message. Focus now goes to the message history. A new test failed before the change.
- At `514a70f`, before this change, `pnpm check:full` passed. So did 76 terminal tests, 81 GPUI tests in a Linux arm64 container with one ignored, 76 shared Kotlin tests on each of Android host and iOS Simulator, the Android debug build and lint, both Xcode debug builds, and the four macOS stub scenarios.
- After this change `pnpm check` passed with 100 Web unit tests, and all 16 browser scenarios passed in Chromium, WebKit and Firefox on rebuilt images. No client was driven by hand and the live macOS smoke test was not repeated.
