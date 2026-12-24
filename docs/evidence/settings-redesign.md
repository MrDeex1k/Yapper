# Settings redesign on macOS, iOS and Android

Date: 2026-12-24. Branch: `feat/cc-attachments-reactions`.

## Change

- Settings use neutral grouped rows. The accent color marks only the confirming button of a form.
- An object with several actions has one menu. Destructive actions are red and come last.
- Changes of order run at once. Other actions open a form or a confirmation that names the object.
- Invitations and the moderation log show dates in the chosen language.
- The channel list refreshes after each change, including a change that another client made.
- macOS text fields are vertically centered in their rows.

## Checks run

- `pnpm check`: passed.
- macOS and iOS simulator Debug builds: passed. `:shared:iosSimulatorArm64Test`: 51 tests passed.
- `:android:assembleDebug` and `:android:lintDebug`: passed.
- macOS, in English and Polish: channel create, rename, move, move to a category and delete; invitation code; password form; application settings; members and roles.
- iPhone 18 Pro simulator, iOS 27.3: every page except participants, file storage and the log; channel form; move of a category.
- Pixel 9 emulator, Android 17, in Polish: invitation code; category move; channel create and delete; list of target categories; channel sheet; role search; empty log.

## Not verified

- The actions on a person in a call, in the new layout on Android.
- The audio settings sheet during a call on iOS.
- Rows of the members and role pages with more than the owner on Android.
- iOS in Polish.
