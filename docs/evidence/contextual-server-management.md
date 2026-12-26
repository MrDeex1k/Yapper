# Contextual server management

| Surface                    | Local evidence                                                                                                                                                                                                                                                                                                                             |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Go, PostgreSQL and LiveKit | `go test -race ./...` passed with disposable PostgreSQL 19 and LiveKit. The store test covers role search, guest exclusion, moderator catalog access and demotion. The media test verifies removal of the selected LiveKit grant, rejection of automatic recovery, successful manual rejoin and a stale action against the previous grant. |
| Web and Electron           | `pnpm check` passed, including lint, generated API types, Web tests and the Electron renderer build. The Web unit suite passed 22 tests. React Doctor reported no findings in the changed React files.                                                                                                                                     |
| Android                    | `:android:compileDebugKotlin` and `:shared:allTests` passed.                                                                                                                                                                                                                                                                               |
| iOS/iPadOS and macOS       | The arm64 iOS Simulator and macOS Debug builds passed.                                                                                                                                                                                                                                                                                     |
| Linux GPUI                 | 11 Rust tests and Clippy with warnings denied passed. The optional end-to-end voice test requires an invitation to a disposable installation and was skipped in the Rust suite.                                                                                                                                                            |
| macOS terminal             | `cargo check --locked` passed on arm64.                                                                                                                                                                                                                                                                                                    |
| Linux terminal             | 11 Rust tests and Clippy with warnings denied passed. Shortcut tests confirm that the new Shift+F9 default preserves earlier F9 bindings.                                                                                                                                                                                                  |

Platform acceptance still needs interactive keyboard, touch, and role-action checks in the clients, a Windows GPUI build and run, and a linked macOS terminal build and run, and a Windows terminal build and run. The LiveKit test exercises real signaling and removal. It does not exercise physical two-way audio.

## Contextual administration review fixes

- All 24 Web acceptance checks passed against a disposable PostgreSQL and LiveKit fixture. Chromium and WebKit passed on macOS. Firefox passed in the pinned Linux browser image after the bundled macOS browser failed to open its profile. The scenarios cover category moves, draft preservation, focus after Back, archiving and deletion, role changes, and updates to an open audit after voice removal.
- `pnpm check` passed. React Doctor reported no findings in the changed React files.
- Android compilation, the shared Gradle suite, and Debug builds for the arm64 iOS Simulator and macOS passed. The shared test checks both values of the voice removal response.
- Linux GPUI and terminal each passed 11 unit tests and Clippy with warnings denied. Windows builds and interactive native UI checks remain open.

## CodeRabbit follow-up

- All 27 Web acceptance checks passed across Chromium and WebKit on macOS and Firefox in the Linux browser image. The new regression covers a participant lookup failure, a visible force-mute confirmation, and opening moderation for a banned author from their message.
- `pnpm check` passed. React Doctor reported no findings in the changed React files.
- Linux GPUI and terminal each passed 11 unit tests and Clippy with warnings denied. The optional GPUI voice test was skipped. The arm64 macOS Debug build passed. Interactive native checks, including keyboard focus with a physical microphone and Windows client behavior, remain open.
