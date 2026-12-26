# Yapper for phones and tablets

Android uses Jetpack Compose. iOS uses SwiftUI, lives in [apps/apple](../apple/README.md), and links the shared Kotlin Multiplatform framework from `shared`. The shared module handles the server contract, per-origin sessions, chat and voice admission. Each platform supplies secure storage and its LiveKit audio adapter. Emulator and simulator runs cover chat, tablet layouts, and muted joins. Physical two-way audio, background calling, and signed distribution still need acceptance evidence.

## Build on a Mac

Use a JDK supported by Gradle 9.9.4 and Android Gradle Plugin 9.5.3, Android SDK 37.1, and Xcode. Set `ANDROID_HOME` or add an untracked `local.properties` with the SDK path. The checked-in Gradle wrapper verifies its distribution checksum. Xcode resolves the exact LiveKit Swift package and builds the shared static framework during the app build.

From this directory:

```sh
./gradlew :android:assembleDebug :android:lintDebug :shared:iosSimulatorArm64Test
xcodebuild -project ../apple/Yapper.xcodeproj -scheme Yapper -configuration Debug -sdk iphonesimulator ARCHS=arm64 build
```

The APKs are in `android/build/outputs/apk/debug`: one per processor (`android-arm64-v8a-debug.apk` for current phones) and `android-universal-debug.apk`. Release builds are shrunk with R8. Select an iPhone or iPad simulator or a signed device target in Xcode to run the Apple client. The Android minimum SDK is 26 and the iOS deployment target is 17.0. The Apple build targets arm64 devices and simulators.

The workspace fills the available window. At 760 dp on Android or 760 points on iOS and iPadOS, the sidebar scales with the window and chat fills the remaining width. Narrower windows use the same channel drawer as phones.

### Signed Android release

Create a keystore once, outside the repository, and back it up: Android accepts an update only from the same key.

```sh
YAPPER_ANDROID_KEYSTORE=/path/to/yapper.jks YAPPER_ANDROID_KEYSTORE_PASSWORD=... \
YAPPER_ANDROID_KEY_ALIAS=yapper YAPPER_ANDROID_KEY_PASSWORD=... \
  ./gradlew :android:assembleRelease
```

Set the passwords from a password manager rather than in shell history. Without `YAPPER_ANDROID_KEYSTORE` the APKs are named `-release-unsigned.apk` and cannot be installed. Raise `versionCode` in `android/build.gradle.kts` for each distributed version, together with `CURRENT_PROJECT_VERSION` in `../apple/iOS.xcconfig` and `../apple/macOS.xcconfig`, so that all three apps carry the same build number.

## Connect to a server

Enter the community's trusted HTTPS origin. The server needs the native bearer signaling support in this revision. Existing browser and GPUI connections continue to use the origin-checked signaling route. Initial installation setup is available in Web.

Debug builds also accept HTTP on loopback for an isolated smoke server. To reach a loopback server from the Android emulator, forward its port with `adb reverse tcp:<port> tcp:<port>` and use the same `127.0.0.1` origin as the server. Voice testing also requires reachable LiveKit ICE ports. Release builds accept trusted HTTPS only. Use a disposable database and guest accounts for development tests.

## Files in messages

Use **Add files** beside the message field for photos and other files. A message holds up to 4 files of up to 100 MB each, with or without text. On iPhone and iPad you can also drop files on the conversation, and a copied image has its own paste button. On Android, images can also come from the keyboard or the clipboard. Images open enlarged, and **Download** asks where to save a file. A send that fails keeps its files and text, so you can try again. The system may stop a long upload when the app goes to the background.

## Staff actions

Sign in with an owner or moderator account. Open the ellipsis beside a channel in the sidebar or channel drawer to manage that channel. Use the ellipsis beside a participant in the current voice room to mute, lift forced mute, or remove them from that room when your role permits it.

Open the server's settings menu and choose **Community settings** on Android or **Settings** on iOS/iPadOS. **Manage channels** includes the full catalog, including archived channels. Only owners can permanently delete channels and open **Members and roles** to search by nickname or participant UUID and grant or revoke moderator access. Owners also set the **Space for files** there. A limit of 0 turns uploads off.

See the [mobile plan](../../docs/plans/stage-6-mobile-plan.md), [verification record](../../docs/evidence/stage-6-mobile.md), and [server contract](../../docs/contracts.md).
