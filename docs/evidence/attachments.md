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

On Windows 11 Pro 10.0.26300, x64, the desktop app attached files from the picker, from Explorer by drag and drop, and by paste, kept four of five files, showed previews and an animated GIF, and saved an identical file. The terminal app listed and saved identical files, numbered a repeated name, and saved `nul.txt` as `_nul.txt`. The check found two defects, both fixed. A picture that the clipboard holds only as a bitmap was sent uncompressed and without a preview; the app now packs it as PNG. One terminal test used a path that is not absolute on Windows. A second check on Windows confirmed both fixes. It put the bitmap on the clipboard with .NET, not with Print Screen or the Snipping Tool.

## Final run

| Command                    | Result                                                                                                                                                                                      |
| -------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pnpm check:full`          | Passed all seven parts.                                                                                                                                                                     |
| Playwright 1.65.1          | Chromium, WebKit and Firefox each passed all 12 scenarios. Firefox ran in the Linux container. Running browsers in quick succession on one stack can hit the sign-in rate limit (HTTP 429). |
| `pnpm test:turn`           | Passed.                                                                                                                                                                                     |
| `:android:assembleRelease` | Built with R8. The APK is unsigned and was not installed.                                                                                                                                   |

## PR 45 follow-up, 2026-12-24

- Local checks included `pnpm format`, `pnpm lint`, `pnpm typecheck:scripts`, `node --test scripts/attachment-archive.test.ts` and `pnpm check:full`. Regression tests cover quota accounting during eviction and retry, an incomplete import, expired draft replacement, preview cancellation and re-entry, and HTTP HEAD for sent and discarded files.
- In isolated Compose projects with PostgreSQL 19 and RustFS, online and coordinated archives verified. The online restore imported one object, and the usage counter and sum both measured three bytes. With a second database row whose object was missing, the coordinated backup failed. The online restore reported one import and one missing file.
- Xcode built the shared staff search change for macOS and the arm64 iOS simulator. The generic simulator build also requested x86_64 and failed to link that architecture. Interactive staff search, real-device scrolling, a timed concurrent deletion during backup, encrypted archives and sustained slow storage were not exercised in this follow-up. No latency or memory benchmark was run.
- Context7 supplied PostgreSQL 19 snapshot documentation and current Node readline documentation without an exact Node version match. The backup drill used Node 26.15.1.

## Missing files and the usage counter, 2026-12-24

- `pnpm check:full` passed all seven parts. New tests cover a cleanup of twelve files with one refused removal, the backfill of migration 0006 over existing attachments, the repair of a wrong usage counter next to an open reservation, and the names in the export log.
- An isolated Compose project with the HTTP smoke overlay held two stored files and one database row without an object. `update` and `scheduled-backup` without `--allow-missing` failed and named the file, and after the failed update all six services ran again. The documented query found its message.
- With `--allow-missing`, `backup`, `scheduled-backup` and `update` completed. `verify` accepted the backup, and `restore` into a second project imported two files and reported one missing. After the update, the server repaired a counter that had been changed by 5 bytes.
- The row was inserted, not left behind by a deleted object. Encrypted backups with a missing file were not run because `age` is not installed on this host.

## Known limits

- Clients preview images up to 20 MB and 40 megapixels. Larger images can only be downloaded.
- The server removes metadata from JPEG, PNG, WebP and GIF files. Other formats, including HEIC and video, keep theirs.
- The bundled RustFS accepts hybrid post-quantum key exchange but also accepts X25519, P-256 and TLS 1.2.
- GPUI does not deliver files copied in a file manager when they are pasted on X11. The picker and drag and drop work.
- A mobile system can stop an upload when the app goes to the background. The user can retry it.

## Not verified

- On Windows: transfer progress and cancel, files over 100 MB, a retry after a failure, damaged images, and a missing or read-only folder in the terminal. Windows 10, ARM64 and release builds.
- The terminal on macOS, Wayland, and a real desktop file portal.
- Physical phones, Android 8 and 9, iOS 17, drag and drop on iPad, and pasting or dragging images on Android.
- An update and rollback of an installation that already holds files, and RustFS under the internal TLS overlay in a running stack.
