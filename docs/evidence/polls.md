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
