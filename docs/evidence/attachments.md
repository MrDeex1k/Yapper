# Attachments verification

Tested on 2026-12-24 on Apple Silicon with macOS 27.3 and containers for Linux arm64. All data and accounts were test fixtures. The [design](../plans/attachments-plan.md) describes the behavior and the [contract](../contracts.md#attachments) lists the endpoints.

## Server and storage

| Check              | Observed result                                                                                                                                                                                                         |
| ------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Go tests           | The race-enabled tests passed against PostgreSQL, LiveKit and RustFS. The new packages also passed three repeated runs.                                                                                                 |
| Metadata removal   | Fuzzing the image cleaner for 20 seconds ran 3.4 million inputs without a failure.                                                                                                                                      |
| Container stack    | `pnpm check:full` covers private uploads, shared and resumed downloads, discarded files, the storage limit, and a message with a file that survives a restart.                                                          |
| 100 MB file        | The limit is 104,857,600 bytes. One more byte returned HTTP 413. A file of exactly that size came back identical, with about 12 MiB of server memory in use.                                                            |
| Backup and restore | A coordinated and an online backup, an encrypted online backup, `verify`, and a restore into another project all passed, with `--verify-persistence`. A second local backup hard-linked the files that had not changed. |
| External S3        | With the external overlay and a separate S3 endpoint, the smoke test, backup and restore passed. Restore refused a bucket that already held data and accepted an empty one.                                             |
| Stopped file store | `check` and `diagnostics` reported it. Chat kept working, and clients offered a retry.                                                                                                                                  |

One container check was unreliable: it read the used space while the server was still removing a discarded file. The server counts a file until its content is gone, so the check now waits for the removal.

## Clients

| Client         | Checked in the running app                                                                                                                                                                                                                                                                                                                                                            | Automated                                                                   |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------- |
| Web            | The Playwright scenarios send, preview, download, retry and delete files.                                                                                                                                                                                                                                                                                                             | Unit tests; see the browser table                                           |
| Desktop (GPUI) | Linux arm64 under X11 with software rendering: paste, drag and drop, previews, viewer, retry, refused fifth and oversized files, identical downloads, storage settings, Polish and English. The file picker ran against a stand-in portal.                                                                                                                                            | rustfmt, Clippy with warnings denied, 51 tests passed and 1 skipped         |
| Android        | Pixel 9 emulator with Android 17: picker, limits, orientation of a rotated photo, GIF, upload and download, cancelled save, viewer, stopped store and retry, storage settings, rotation, Polish and English.                                                                                                                                                                          | Debug build, lint                                                           |
| iOS            | iPhone 18 Pro simulator with iOS 27.3: the same scenarios with the photo and file pickers and image paste.                                                                                                                                                                                                                                                                            | Shared Kotlin tests on the simulator                                        |
| macOS          | The file picker, paste of several files, an image and text, drag and drop, four files at most, a file over 100 MB, previews with an animated GIF and a turned photo, the viewer with zoom, saving with a new name, over an existing file and after a cancel, the file store down and a retry, an edit to empty text, deletion with freed space, the storage view, Polish and English. | Build and the live Swift smoke test, which sends and reads files and images |
| Terminal       | Linux arm64 under tmux: list, save, repeated names, reserved names, progress, cancel without a partial file, identical 100 MB file, stopped store, Polish and English.                                                                                                                                                                                                                | rustfmt, Clippy with warnings denied, 47 tests passed                       |

The check on macOS found two defects, both fixed. Dropped text files were ignored and dropped images lost their names, because the system described only their content. Saving used a panel that moves a file into a folder without showing its name; the app now opens the usual save panel.

## Final run

| Command                    | Result                                                                                                                                                                                      |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pnpm check:full`          | Passed all seven parts.                                                                                                                                                                     |
| Playwright 1.65.1          | Chromium, WebKit and Firefox each passed all 12 scenarios. Firefox ran in the Linux container. Running browsers in quick succession on one stack can hit the sign-in rate limit (HTTP 429). |
| `pnpm test:turn`           | Passed.                                                                                                                                                                                     |
| `:android:assembleRelease` | Built with R8. The APK is unsigned and was not installed.                                                                                                                                   |

## Known limits

- Clients preview images up to 20 MB and 40 megapixels. Larger images can only be downloaded.
- The server removes metadata from JPEG, PNG, WebP and GIF files. Other formats, including HEIC and video, keep theirs.
- The bundled RustFS accepts hybrid post-quantum key exchange but also accepts X25519, P-256 and TLS 1.2.
- GPUI does not deliver files copied in a file manager when they are pasted on X11. The picker and drag and drop work.
- A mobile system can stop an upload when the app goes to the background. The user can retry it.

## Not verified

- The desktop and terminal apps on Windows, the terminal on macOS, Wayland, and a real desktop file portal.
- Physical phones, Android 8 and 9, iOS 17, drag and drop on iPad, and pasting or dragging images on Android.
- An update and rollback of an installation that already holds files, and RustFS under the internal TLS overlay in a running stack.
