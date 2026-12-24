# Yapper for Windows and Linux

This native GPUI client supports saved servers, guest admission, staff sign-in, and text and voice channels. Chat loads recent messages and older pages, receives live changes, and supports editing or deleting messages where the server permits it. Messages can carry files. Voice uses LiveKit with system audio by default. The microphone starts muted. The interface is available in English and Polish. Web is the visual reference.

The app embeds the Web wordmark image, [Inter 4.1](https://github.com/rsms/inter/releases/tag/v4.1), and bundled Lucide 1.77.0 glyphs. The font and icon licenses are bundled in [assets/fonts](assets/fonts) and [assets/icons](assets/icons).

## Build and run

Install the pinned Rust toolchain with rustup and run these commands from this directory. Use the platform prerequisites below.

```sh
cargo build --locked
cargo run --locked
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```

- **Windows:** use the MSVC toolchain with Visual Studio C++ Build Tools, a Windows SDK, and LLVM with `clang-cl`. Set `$env:RUSTFLAGS = "-C target-feature=+crt-static"` in the build shell, then run `cargo build --locked --target x86_64-pc-windows-msvc`. The static C runtime matches the pinned LiveKit WebRTC library. Use Windows Credential Manager for guest sessions.
- **Linux:** use a desktop session with X11 or Wayland, a Vulkan driver, and Secret Service for saved guest sessions. Install Clang 21, pkg-config, the C/C++ build tools, and headers for GLib, fontconfig, FreeType, xkbcommon (including `libxkbcommon-x11-dev` on Ubuntu), Wayland, XCB, Vulkan, ALSA, PulseAudio, udev, and libjpeg. On Ubuntu 26.04 set `CC=clang-21` and `CXX=clang++-21`. Running the checks needs access to the published LiveKit WebRTC artifact. Install an emoji font such as Noto Color Emoji to see every reaction. GPUI prefers a text font that contains the character, so with DejaVu Sans installed some emoji appear in one color.

## Prepare the pinned WebRTC SDK

[Cargo.fetches.lock](Cargo.fetches.lock) records the native LiveKit WebRTC archive, size, and SHA-256 for Linux ARM64, Linux x64, and Windows x64 MSVC. The helper uses Python 3.11 or later to verify the archive against the lock, unpack it into `target/webrtc-locked/`, and print the SDK path. Repeated runs reuse the extracted SDK. The Cargo build receives it through LiveKit's `LK_CUSTOM_WEBRTC` variable.

On Linux:

```sh
webrtc_dir=$(python3 prepare-webrtc.py) &&
  LK_CUSTOM_WEBRTC="$webrtc_dir" cargo build --locked --release
```

On Windows PowerShell, run from the MSVC build environment:

```powershell
$webrtcDir = python prepare-webrtc.py
if ($LASTEXITCODE -ne 0) { throw "WebRTC preparation failed." }
$env:LK_CUSTOM_WEBRTC = $webrtcDir
$env:RUSTFLAGS = "-C target-feature=+crt-static"
cargo build --locked --release --target x86_64-pc-windows-msvc
```

After upgrading `webrtc-sys`, put [Blaze v0.20261029.7](https://github.com/indexable-inc/blaze/releases/tag/v0.20261029.7) on PATH or set `BLAZE_BIN` to its absolute path. Verify the Blaze archive using the release's checksums. Run `./blaze.sh lock-native` from a shell on Linux and review the three generated pins before committing them. To prepare an SDK for another platform, pass its Rust target triple to `prepare-webrtc.py --target`. See the [Stage 4 Blaze evaluation](../../docs/evidence/stage-4-blaze.md) for compiler compatibility.

Use a trusted HTTPS installation. Debug builds also allow HTTP on a loopback address for disposable local tests. The app opens the last used server at start; **Change server** turns that off until the next successful connection. Enter a nickname and an invitation when the server requires one. Select a text channel to read messages or send one with Enter. Archived channels are read-only.

Join a voice channel and use **Enable microphone** or open **Audio settings** and turn on **Push to talk**. In push-to-talk mode, hold Space with the window active. The message field and role search capture Space for typing. Moving focus to either field, releasing Space, or switching to another window mutes the microphone. If a short connection loss silences an active microphone, it turns on again when the same session resumes within 10 seconds. It stays muted in push-to-talk mode, after a forced mute or deafening, and when a new voice session replaces the old one. Leave voice before changing servers. If saved credentials cannot be read or restored, retry from the server chooser. If an admitted session cannot be saved, it stays in memory for the current run.

To talk while another app is active, also choose a **Key in other apps** in the same menu. Yapper takes that key from other apps only during a call in which you can speak. If another app already holds the key, the menu says so. This works on Windows and X11. Wayland does not let an app take a key, so the choice does not appear there.

Press Enter or Ctrl+Enter to send a message and Shift+Enter to add a line.

## Files in messages

Add up to 4 files of at most 100 MB each with the paperclip, by dropping them on the chat, or by pasting. A message can consist of files alone. JPEG, PNG, WebP, and GIF files show a preview that opens larger. Every file can be saved to a folder you choose. A failed upload stays beside the message field, where you can retry or remove it.

On Linux, choosing and saving files needs a desktop portal (`xdg-desktop-portal` with a backend for your desktop). On X11, GPUI does not pass on files copied in a file manager, so drop those files instead. Pasting a copied image works.

## Notifications and the window

The window title counts the channels with new messages. To get system notifications while the window is in the background, choose **Notify about new messages** in the display settings menu. A notification names the channel and leaves out the message text. On Windows, a newer one replaces it. On Linux, each one stays until the desktop removes it.

The window reopens at its last size and maximized state. Windows also restores its position; on Linux, the desktop chooses it.

## Staff actions

Sign in with an owner or moderator account and use the ellipsis beside a channel or category in the sidebar. **Categories** includes empty categories. **Archived channels** lists archived voice channels. Use the ellipsis beside an eligible participant in the current voice room to force or lift microphone mute or remove them from that room.

Open **Manage channels** to create channels or categories. Owners can also open **Members and roles** from that menu to search by nickname or participant UUID and grant or revoke moderator access, and **Space for files** to see the space in use and change its limit. Permanent channel deletion is available to owners in the channel's menu.

Open **Account** beside your name to change your password, sign out, or sign out everywhere. Leave voice before signing out.

## Integration smoke test

Set `YAPPER_GPUI_TEST_SERVER` and `YAPPER_GPUI_TEST_INVITATION` in a local, private environment for a disposable Yapper installation. Run the ignored native smoke case with the pinned toolchain.

```sh
cargo test --locked joins_through_yapper_signaling_gate -- --ignored
```

This exercises guest admission, credential restoration when a store is available, the grant, the WebSocket upgrade through Go, the native SDK room connection, and release of the grant. Verify microphone capture and audible playback separately on physical Windows and Linux setups.

See the [desktop acceptance record](../../docs/evidence/stage-4-desktop.md) and [Stage 7.5 verification](../../docs/evidence/stage-7-5-verification.md) for platform coverage.

The Inter 4.001 fonts in `assets/fonts` are modified: their character maps no longer contain the heart ❤ (U+2764). Inter draws it in one color, so without the entry the heart comes from the emoji font of the system. Repeat this change when you update the fonts.

The GPUI 0.3.0 dependency graph no longer includes the older `xattr` dependency that required a `libc` compatibility pin. Keep the committed lockfile when building.
