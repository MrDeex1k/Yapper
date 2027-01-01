# Yapper for Mac, iPhone and iPad

`Yapper.xcodeproj` builds both Apple applications from this directory:

- `shared/`: views, app model, and assets that both applications use.
- `ios/`: sources only for iPhone and iPad. The **Yapper** target links the Kotlin framework from [apps/mobile](../mobile/README.md), which also has its build steps.
- `macos/`: sources only for the Mac, including its own server client. The **YapperMac** target needs only Xcode and the pinned LiveKit Swift package, without Gradle or the Android SDK.

The rest of this page covers the Mac application. It needs macOS 26 or later on Apple Silicon. In Xcode, select **YapperMac** and **My Mac**.

From the repository root, build a local development copy with:

```sh
xcodebuild -project apps/apple/Yapper.xcodeproj -scheme YapperMac \
  -configuration Debug -destination 'platform=macOS,arch=arm64' \
  -derivedDataPath .tmp/mac-build CODE_SIGN_IDENTITY=- build
open .tmp/mac-build/Build/Products/Debug/Yapper.app
```

The sandbox permits outbound connections and the local socket bindings used by WebRTC ICE. macOS requests microphone permission when enabling capture. Enable **Push to talk** in **Audio settings**. Space activates foreground push-to-talk while the workspace has keyboard focus. Typing in chat and switching away release the shortcut.

To talk while another app is active, also choose a **Key in other apps** in **Audio settings**. macOS needs no permission for it. Yapper takes the key from other apps only during a call in which you can speak, and the key also works after you close the window.

Closing the window leaves the app and its call running; Quit ends both. During a call, a menu bar icon holds the call controls and opens the window again. **Channels** switches text channels (Option-Command-Up/Down) and **Conversation** controls the call: microphone (Shift-Command-M), deafen (Shift-Command-D), and leave (Shift-Command-E).

The Dock icon counts the channels with new messages. Notifications are off by default. **Settings** turns them on, and they name the channel without the message text. macOS hides the Dock count of an app that has used the notification center without permission for badges, so the app touches the center only while notifications are on.

Yapper opens the last server again at launch. It keeps the unsent text of each channel until you quit, and it reconnects when the network returns or the Mac wakes. After a connection gap of up to 10 seconds, a microphone that was on returns by itself. After a longer gap, or in push-to-talk, it stays muted.

To send files, use **Add files** beside the message field, drop them on the conversation, or paste them. A message holds up to 4 files of up to 100 MB each, with or without text. Images open enlarged in the conversation. **Download** asks where to save a file. The sandbox lets Yapper read and write only the files you choose.

To find a message, choose **Search messages** (⌘F) in the **Conversation** menu or the toolbar. The search covers message text and file names, in this channel or in all channels. Opening a result shows the messages around it, and **Back to newest** returns to the end of the conversation. Yapper keeps the last search only until you sign out or change the server.

Message text size is selectable in **Settings** and persists across launches. Local Debug and ad-hoc Release builds have been exercised on Apple Silicon. Clean-machine installation, notarization, and physical two-way audio remain open. See the [Stage 7 verification record](../../docs/evidence/stage-7-macos.md).

## Distribution build

```sh
YAPPER_APPLE_TEAM=<team id> YAPPER_NOTARY_PROFILE=<profile> apps/apple/release-macos.sh
```

The script needs a **Developer ID Application** certificate in Keychain and notary credentials saved once with `xcrun notarytool store-credentials <profile>`. It archives the Release build, signs it with the hardened runtime, notarizes and staples it, and writes a ZIP with its SHA-256 to `dist/macos`. Without the profile the application is signed only. Without the team it gets a local signature, which is useful only on the same Mac.

## Moving from Web

Select the same trusted HTTPS community used in Web. Staff sign in with their existing account. A browser guest joins with a new native guest identity and may need another invitation. The Mac stores its own per-server credentials in Keychain. Existing channel history lives on the server and appears after admission. The browser guest keeps ownership of its messages. Initial server setup remains available in Web. Debug builds additionally accept HTTP on loopback.

## Staff actions

Use the ellipsis beside a channel in the sidebar for channel actions. In the active voice channel, use the ellipsis beside an eligible participant to force or lift microphone mute or remove them from that room.

From the gear beside your name, open **Settings** for the full catalog in **Manage channels**, including archived channels. Owners can permanently delete channels and use **Members and roles** to find registered users by nickname or participant UUID and grant or revoke moderator access. Owners can also set a new password for a moderator there; that signs the moderator out everywhere.

Owners set the **Space for files** in **Settings**. A limit of 0 turns uploads off.

The same gear menu lets staff change their own password or sign out everywhere.

## Local chat smoke test

Use an existing disposable, open-admission loopback server with a writable default text channel, a second text channel, and file storage. The smoke test admits two temporary guests, sends a message, observes its edit and deletion on the other client, and reconnects one guest with the same credential. It also covers per-channel drafts, visited-channel history, a network change, opening the last server again, and sending, downloading, and deleting files, and creating, voting in, and closing a poll. It also checks origin normalization and message limits. For message search it writes about 150 messages, so it waits when the server limits the rate.

```sh
mkdir -p .tmp
swiftc -parse-as-library apps/apple/macos/{CommunityClient,CommunityTransport,CommunityTypes,Unread,Attachments,LocalFiles,FileDrafts,FileTransfer,Reactions,Polls,Staff}.swift \
  apps/apple/tests/CommunitySmoke.swift -o .tmp/mac-community-smoke
.tmp/mac-community-smoke http://127.0.0.1:8090
```

Add `--watch` to keep one guest connected and print each connection change. Pause or restart the disposable server meanwhile to check dead-connection detection and retries. Stop it with Ctrl+C.

`CommunityFailures.swift` checks refused, lost, and late answers against its own stub, so it needs no server:

```sh
swiftc -parse-as-library apps/apple/macos/{CommunityClient,CommunityTransport,CommunityTypes,Unread,Attachments,LocalFiles,FileDrafts,FileTransfer,Reactions,Polls,Staff}.swift \
  apps/apple/tests/CommunityFailures.swift -o .tmp/mac-community-failures
.tmp/mac-community-failures
```
