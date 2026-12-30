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
