# Yapper Terminal

Yapper Terminal is the Stage 8 keyboard client for chat, voice, and staff administration. Enter a Yapper community's HTTPS origin, then enter a nickname and an invitation code if the community requires one. At the next start, the client connects to the last server and restores a remembered guest. Press Esc to cancel connecting. To leave that server for good, press F4 and enter another origin. Use Web to set up a community. Start with `yapper-terminal --staff SERVER` to sign in with an owner or moderator account. Staff sessions are temporary and sign out on normal exit. In the workspace, press Shift+F9 to open administration for the highlighted channel, the current voice participants, and the wider catalog. Owners can also search eligible accounts to grant or revoke moderator access. The end of the list also lets you change your password, which ends your other sessions, or sign out everywhere, which ends this session too. The administration screen stays open after a change and follows changes made by others. Rebind the shortcut in F2 if needed.

If staff sign-in succeeds but loading the workspace fails, you can retry. Cancelling or exiting at that point signs out the temporary session. If the open text channel is permanently deleted, the workspace clears its selection and prompts you to select a channel.

## Build and run

Install Rustup and the build tools for the target. From this directory:

```sh
cargo build --locked
cargo run --locked -- --lang en
cargo fmt --check
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
```

Pass `--lang pl` to use Polish for one run. A language chosen with F1 is remembered. Pass a server origin as the last argument to connect to it at once. Enter invitation codes inside the masked form.

- **macOS arm64.** Install Xcode or the Xcode Command Line Tools. The CLI embeds a microphone usage description and loads the Objective-C categories required by WebRTC. If macOS asks for microphone access, grant it to the terminal or application it identifies. Local rebuilds can prompt for Keychain access again.
- **Linux GNU.** Use a compiler compatible with the pinned WebRTC archive, with C/C++ tooling, pkg-config, ALSA and PulseAudio development libraries. The arm64 build was tested on Ubuntu 26.04 with Clang 21. Secret Service needs a running session bus and unlocked vault. Voice uses the system input and output.
- **Windows x64.** Use the MSVC toolchain with Visual Studio C++ Build Tools, a Windows SDK, and LLVM with `clang-cl`. Build from this directory so Cargo loads the static CRT configuration required by the WebRTC library. The `1395299` development build passed a Windows 11 runtime smoke test on 2026-11-26. Physical audio and clean-machine installation remain open. See the [Stage 8 verification record](../../docs/evidence/stage-8-terminal.md).

Cargo uses the WebRTC archive selected by the locked LiveKit SDK. For a checksum-verified Linux or Windows build, use the [GPUI archive preparation procedure](../desktop-gpui/README.md#prepare-the-pinned-webrtc-sdk) for your target and set `LK_CUSTOM_WEBRTC` to the resulting SDK directory before building this crate. For macOS arm64, the [upstream release](https://github.com/livekit/rust-sdks/releases/tag/webrtc-a6e4448) publishes `webrtc-mac-arm64-release.zip` with SHA-256 `60a360bf5789ba95d3291b5f6686c4356cf64592f4bd41373ee59c6f45044546`. Verify it before extracting and point `LK_CUSTOM_WEBRTC` at the extracted `mac-arm64-release` directory.

For a local installation, run `cargo install --locked --path .` from this directory. Release builds require HTTPS with a trusted certificate. Debug builds also accept loopback HTTP for disposable tests.

## Keyboard controls

| Key            | Action                                                         |
| -------------- | -------------------------------------------------------------- |
| F1             | Switch English and Polish                                      |
| F2             | Open shortcut settings                                         |
| Tab, Esc       | Switch between channels and chat, or return to channels        |
| ↑, ↓, Enter    | Move in the channel list and open a text channel or join voice |
| Enter in chat  | Send the draft, or retry unsent messages when it is empty      |
| Ctrl+U in chat | Clear the draft, or discard an unsent message when it is empty |
| PgUp, PgDn, F6 | Scroll history or load an older page                           |
| F5, F7         | Toggle the microphone or leave voice                           |
| F3             | Search messages                                                |
| F9             | Open voice settings                                            |
| F10            | List and save files                                            |
| F12            | List polls and vote                                            |
| F4, F8         | Return to the server prompt, or refresh and reconnect now      |
| Ctrl+C         | Exit the client and leave voice                                |

### Read messages

A `●` marks a text channel with new messages from other people. The mark disappears when you open the channel, and it is not kept after you exit. Older messages load when you scroll to the top. The view stays in place when a message arrives while you read history.

### Search messages

Press F3, type at least three characters, and press Enter. Matches are bold and underlined. Select a result with ↑ or ↓ and press Enter to open it. Tab switches between all channels and the open one, and Esc closes the search. The query and the results stay until you change servers or exit, and they are never saved to disk.

A result from older history opens with the messages around it. While you read there, new messages do not appear in the view, and a `●` shows that some arrived. Scroll down to load newer messages, or press Esc to return to the newest ones. Sending a message also returns you there.

### Send messages

In chat, Alt+Enter or Ctrl+J starts a new line, and ↑ and ↓ move between lines. Ctrl+← and Ctrl+→ move by word, Ctrl+W deletes the previous word, and Home and End move within the line.

You can keep typing while a message is being sent. Messages leave in the order you wrote them, and each text channel keeps its own draft until you exit. If a message fails, it stays at the end of the history as **Not sent**, and later messages wait behind it. A retry uses the original request ID, so the server does not store the message twice.

Pasted text keeps its line breaks, shown as ⏎ in the input. On Windows, the client recognizes pasted text by how quickly the keys arrive, so a paste of one or two characters counts as typing.

### Files

Files in a message appear below its text with their name and size. F10 lists the files of the loaded messages, the newest first. Select one with ↑ or ↓ and press Enter to save it. Press Esc to cancel the download. The older-messages key (F6) loads more of the history.

The line below the list is the folder for saved files. It starts with your downloads folder, and `~` means your home folder. A change lasts until you exit. The client never replaces a file: it adds a number to the name instead. It also replaces characters that a file name cannot contain on every system. An unfinished download leaves no file.

This client does not send files or show pictures. Use another Yapper client for that.

### Reactions

Reactions appear below a message with the names of the people who chose them. An emoji names three people and counts the others, such as `+2`. Your own reactions use the accent color. This client does not add or withdraw reactions. Use another Yapper client for that.

### Polls

A poll appears below its question, one line for each option with the number of votes and the people who chose it. `[x]` marks your own choice. F12 lists the loaded polls, newest first, with every voter. Page Up and Page Down scroll through long lists of voters. Closed polls keep their totals. Move between the options with ↑ and ↓, and press Enter to vote or to withdraw your vote. You can choose several options. If the selected poll is deleted, choose the next option with an arrow key before you vote. The older-messages key (F6) loads more of the history. If your saved shortcuts already use F12, the list gets the next free key, which F2 shows.

This client does not create or close polls. Use another Yapper client for that.

### Voice settings

F9 lists the microphones, the speakers, and the people in the call. Changes apply at once and are saved in `settings.json`. You can mute a person for yourself only. The LiveKit SDK for Rust has no volume control for one person, and terminals do not report key releases reliably, so per-person volume and push-to-talk are not available here.

### Customize shortcuts

Open **Shortcuts** with F2 from the server prompt or workspace. Select an action with ↑ or ↓, press Enter, then press the new key. Each accepted change applies to the workspace immediately. If the key is already assigned, choose another one. F3 restores all defaults, and Esc cancels capture or returns to the previous screen.

Bindings work across server connections and are saved in `shortcuts.json` under the local user directory:

- macOS uses `~/Library/Application Support/yapper-terminal/`.
- Linux uses `$XDG_CONFIG_HOME/yapper-terminal/` or `~/.config/yapper-terminal/`.
- Windows uses `%APPDATA%\yapper-terminal\`.

The same directory holds `settings.json` with the language, the last server, and the voice settings.

F2 always opens settings. Ctrl+C exits during normal use. When recording the Quit shortcut, it restores that binding. The server prompt and shortcut editor use their own navigation keys.

Voice starts muted. A reconnect or permission change requires another explicit unmute. Chat stays available while you talk. Archived text channels are read-only. If the credential store cannot be used, F3 offers a temporary guest session that lasts for the current connection.

See the [Stage 8 acceptance record](../../docs/evidence/stage-8-terminal.md) for the operating systems and scenarios exercised.
