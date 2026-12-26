# Reactions verification

Tested on 2026-12-24 on Apple Silicon with macOS 27.3 and containers for Linux arm64. All data and accounts were test fixtures. The [design](../plans/reactions-plan.md) describes the behavior.

## Server

| Check              | Observed result                                                                                                                                                       |
| ------------------ | --------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Go tests           | The race-enabled tests passed against PostgreSQL, LiveKit and RustFS. Static analysis reported nothing.                                                               |
| Migration          | Migration 0005 ran on a database that already held messages, and the server started healthy.                                                                          |
| Edit protection    | An edit that was open while another person reacted was accepted. The reaction stayed.                                                                                 |
| Backup and restore | An encrypted coordinated backup was decrypted, verified, and restored into another project. `--verify-persistence` found both reactions in the order they were added. |

## Clients

| Client         | Checked in the running app                                                                                                                                  | Automated                                             |
| -------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------------------- |
| Web            | The Playwright scenarios add, withdraw and show reactions.                                                                                                  | Unit tests; see the final run                         |
| Desktop (GPUI) | Linux arm64 under X11 with software rendering: the reaction scenarios below.                                                                                | rustfmt, Clippy with warnings denied, 54 tests passed |
| Android        | Pixel 9 emulator with Android 17, in Polish.                                                                                                                | Debug build, lint                                     |
| iOS            | iPhone 18 Pro simulator with iOS 27.3, in English.                                                                                                          | Shared Kotlin tests on the simulator                  |
| macOS          | In Polish.                                                                                                                                                  | Debug build without Swift warnings                    |
| Terminal       | Linux arm64 under tmux, in Polish and English: names of the people who reacted, a count for the fourth and later ones, and new reactions without a restart. | rustfmt, Clippy with warnings denied, 48 tests passed |

The scenarios in the clients that add reactions were: add from the quick choice and from the full list, withdraw, see who reacted, receive reactions of other people, edit a message that has reactions, and open an archived channel.

## Windows

Checked on Windows 11 Pro 10.0.26300, x64, at 125% scaling, with Rust 1.100.1. Both apps build. The desktop app offered the quick choice and all 40 emoji, added and withdrew reactions, received the reactions of other people, and showed who reacted, in Polish and English. In Windows Terminal the terminal app showed all 40 emoji in color with aligned columns, and new reactions without a restart. When a line wraps, an emoji can end up apart from its names.

The check found that the desktop app drew ❤️ in one color, because the bundled Inter fonts contain that character. It is now removed from their character maps. A second check on Windows showed a red heart in the reactions, both lists of emoji, the names of the people who reacted, message text and the composer. Text still used Inter. The desktop app passed 55 tests and the terminal app 48, with rustfmt and Clippy clean.

## Final run

| Command           | Result                                                                                                                      |
| ----------------- | --------------------------------------------------------------------------------------------------------------------------- |
| `pnpm check:full` | Passed all seven parts. The persistence check then gained the reactions and passed in the restore above, with `pnpm check`. |
| Playwright 1.65.1 | Chromium, WebKit and Firefox each passed all 13 scenarios, one of them for reactions. Firefox ran in the Linux container.   |
| `pnpm test:turn`  | Passed.                                                                                                                     |

## Known limits

- The terminal names three people for each emoji and shows the rest as a number.
- GPUI on Linux takes emoji from the installed fonts. With DejaVu Sans before a color font, some emoji have one color.

## Not verified

- On Windows: archived channels, more than 12 people for one emoji, light themes, other scaling, and the accent of the participant's own reaction in the terminal. Windows 10 and ARM64.
- The terminal on macOS, and the desktop app under Wayland or with hardware rendering on Linux.
- Physical phones, Android 8 and 9, and iOS 17. iOS ran only in English and Android only in Polish.
- TalkBack, VoiceOver and other screen readers with the reaction controls.
