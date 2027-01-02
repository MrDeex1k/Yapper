# Client interface verification

## Phase 0 — baseline, 2026-12-26

Source 986dfc6 on macOS. Local Web unit suite passed 62 tests. The [desktop](../assets/yapper-web.png) and [phone](../assets/yapper-web-phone.png) captures are historical. The [settings review](settings-redesign.md) covered grouped settings on Apple and Android. Preserve those and the [terminal shortcuts](stage-8-terminal.md). No fresh screenshots, participant observations or physical audio results yet.

### Shared walkthrough

Use the disposable [Web test installation](../../test/e2e/compose.yaml) and [community scenarios](../../test/e2e/community.spec.ts). Join as owner, moderator, and guests Aleksandra Żółkiewicz and Adam. Use channels general, zdjęcia, cisza (empty), historia (archived) and Spotkanie całego zespołu (voice). Leave a draft in general. Send two consecutive messages, edit the second, add a file and reaction, then post as Adam in zdjęcia while Aleksandra reads general. Load an older page, interrupt a send offline, restore connectivity and check scroll and draft recovery.

Record whether each person independently finds channels, mutes, opens audio settings without disconnecting, reacts and returns to the draft. Capture entry, restore, channel list, chat, call, settings and reconnect with synthetic content only. Record attempts and assistance separately. This walkthrough has not yet been run against live services.

### Interface reference

| Role                            | Web / GPUI / Apple / Compose                                                              | Terminal                           |
| ------------------------------- | ----------------------------------------------------------------------------------------- | ---------------------------------- |
| Navigation, conversation, panel | #111113, #1b1b1e, #222225                                                                 | Pane, history, focused overlay     |
| Author, body, time              | Semibold, regular, smaller muted. #f1f1f3 primary and #a6a6ae secondary                   | Bold author, plain body, time      |
| Selected, focus, disabled       | #2d2d32 selection, #ac89fc focus, muted with disabled semantics                           | Highlight, cursor, inactive label  |
| Actions                         | 4–8 logical units between related actions, 12–16 outer padding. Preserve native tap areas | Show current bindings              |
| Call                            | Microphone, headphones, sliders, red phone last. State separate from action               | Status text and active keys        |
| Message                         | Reaction, copy, own edit, allowed moderation, delete last with confirmation               | Read reactions and save files only |

Map roles to Web CSS and Base UI, GPUI appearance, Apple shared colors and Compose theme. Retain native fonts. Guests manage their own messages. Staff can moderate others and manage channels. Reserve invitations, roles and permanent channel deletion for owners. Keep server authorization authoritative.

### Platform baseline and open checks

- Desktop and mobile Web use different control counts, both place leave before details. Mobile navigation currently expands inline.
- Windows and Linux share the 254 px GPUI sidebar. [Earlier Linux testing](conversation-feedback.md) found clipped microphone status. Recheck both platforms.
- macOS already stacks status above actions. iPhone, iPad and Android phone/tablet use a single line of call controls and up to three 44-unit actions beside the author. Check large text and touch on each.
- Terminal on macOS, Windows and Linux uses adaptive shortcut rows. Recheck narrow layouts and remapped bindings separately.

Next step: correct the call dock and run the [platform scenarios](../plans/client-ui-plan.md#platform-work-and-acceptance). All platform acceptance remains open.

## Phase 1 — call controls

Web now puts disconnect after details. GPUI stacks the sidebar summary above the controls. Graphical clients distinguish disabled sound and listen-only mode from a muted microphone. The terminal already names the active voice state. Added a Web browser regression assertion for the last button.

Local lint, formatting, workspace type checks, 62 Web tests, Web build, three translation checks, Android debug assembly and lint, and macOS debug build passed. Swift parsing passed. Browser execution, iOS build, GPUI compilation and physical audio remain open at this checkpoint. Next: reduce message header controls.

## Phase 2 — message actions

Web, Apple and Android now group copy, edit and confirmed delete in a menu, with a separate reaction control. Web preserves native link and selected-text context menus. Touch clients retain a visible trigger. GPUI still uses individual buttons. Terminal actions are unchanged.

Web lint, formatting, types, 62 tests including edit focus and restoration, build and translation checks passed. Both Apple Debug builds and Android debug assembly and lint passed. The iOS simulator build also covers phase 1. Browser scenarios are running on the disposable fixture. Device gestures, focus after deletion and GPUI remain open. Next: mobile navigation.

## Phase 3 — narrow navigation

Web uses a modal side drawer with focus return. Android uses a Material drawer and Back. iPhone and narrow iPad windows overlay the channel list and hide the covered chat from accessibility. Wide layouts keep both columns. Explicit close controls avoid depending on a swipe.

The first Chromium run used the pre-menu ingress build and failed two cases. Rebuilding the disposable installation from current sources passed all 13 Chromium scenarios, including draft preservation across Escape, nested sign-in, message actions and voice button order. Web lint, format, type checks, tests and build, iOS Simulator build, Android assembly and lint passed. Physical gestures, assistive technology and resizing during calls remain unverified. Next: consecutive message grouping.

## Phase 4 — consecutive messages

Web, Apple and Android suppress repeated author headers and avatars for adjacent messages from the same participant up to five minutes apart on the same local day. GPUI retains a muted author on a smaller row and terminal retains the name at normal weight for scrolling context. Each client keeps independent message actions and times within its scope.

63 Web tests passed, including identity, channel, midnight, invalid date, negative interval and five-minute boundary cases. Web lint, formatting, types, build and all 13 Chromium scenarios passed. Android assembly and lint and both Apple builds passed. Swift parsing passed after adjusting an accessibility label. Rustfmt ran in Linux. Rust builds, screen reader review and manual pagination checks remain open. Next: typography, avatar colors and feedback.

## Phase 5 — visual hierarchy and feedback

Graphical clients map the last hexadecimal digit of a participant UUID modulo four to #394356, #31504b, #574139 and #513e50. Web caps prose at 80ch, uses a send arrow, labels initial history loading and highlights speaking and reaction feedback. Apple caps long text. Android and Web avoid suggesting a post in an empty archive. GPUI now groups copy, edit and delete. The terminal omits inactive microphone and leave hints.

64 Web tests, lint, formatting, types, Web build, three localization checks, both Apple builds, Android debug assembly and lint passed. Rustfmt ran. Linux compilation is in progress. Native interaction, accessibility, motion and usability reviews remain open. Next: optional local display choices.

## Phase 6 — local appearance

Web, Apple, Android and GPUI provide compact spacing, neutral initials and a reset scoped to those choices. Changes apply to the conversation immediately. The terminal keeps its contextual footer and existing F2 bindings.

The local workspace check passed, including 64 Web tests. All 42 browser scenarios passed across Chromium, Firefox and WebKit, including persistence after reload and resetting appearance. Android assembly and lint and both Apple Debug builds passed. Rustfmt passed. The first Linux build stopped because the WebRTC archive requires Clang 21 and Debian supplied 19. Retrying with Ubuntu 26.04. Next: verify Linux and record the outstanding device acceptance.

### Follow-up checks

A Polish Web capture at 320 px showed the profile row leaving a few characters for the nickname, so its controls now wrap to a second line. Archived empty channels no longer suggest writing on Apple and GPUI, and GPUI caps message text at 720 px.

`cargo check` and Clippy passed for both Rust clients on Ubuntu 26.04 with Clang 21. Rust tests passed: 48 and 55, with one voice test ignored because it needs a disposable installation. The shared mobile suite passed 53 tests on the iOS simulator target. All 42 browser scenarios passed again, now covering grouping after reload and compact spacing at 320 px.

### Web refinement

Screenshots of a seeded community at 1280, 390 and 320 px showed three faults that the scenarios had missed. Grouped messages still spent a full line on their controls, the leave button sat outside the screen at 320 px during a call, and the message menu opened away from the pointer.

- Grouped messages no longer take a header line. Their time sits in the avatar gutter, shown on hover for pointer devices and always on touch.
- The message menu opens at the pointer. In Safari a right click on text did nothing, because Safari selects the word before it asks for a menu. Only a selection made before the click now keeps the browser's own menu.
- After a deletion the focus moves to the neighboring message, or to the composer when none is left.
- One new message at the live edge slides in over 190 ms. Hydration, pagination, reconnect and bursts stay still, as does everything under reduced motion.

New browser assertions cover the pointer position, the focus after deletion and the leave button at 320 px. All 42 scenarios passed across Chromium, Firefox and WebKit, and `pnpm check` passed. Not verified: screen readers, physical audio, a physical phone, and motion timing beyond automated runs.

### Native refinement

Apple, Android and GPUI now follow the Web layout for grouped messages: no header line, the time in the avatar gutter and the controls in a right column. On phones one overflow button replaces the two buttons, and its menu starts with the reaction action. Long press opens the same actions.

Running the apps against the seeded community on a Pixel 9 emulator and an iPhone 16e simulator (iOS 18.6) exposed faults that the builds had not shown. All are fixed and were checked again on the same devices:

- The gutter time and the header time used different clock formats on Android in Polish and on iOS in English.
- The iOS channel drawer sat in the middle of the screen instead of at the leading edge.
- A swipe that closed the iOS drawer also opened the channel under the finger. A fast swipe and a slow drag now only close it, a short drag springs back, and a tap still opens a channel.
- On iOS a first reaction to the newest message stayed hidden behind the composer.

Joining, the message menu, adding a reaction, the drawer and long press were exercised on both phones, with the chat in both languages. Android assembly and lint and both Apple Debug builds passed. For GPUI, Clippy passed with warnings denied, and 55 tests passed with one ignored.

The macOS app was then checked on screen on a MacBook against the same seeded community, at 1100 × 740 and 640 × 492 points. The check covered joining, grouped and wrapped messages, the reaction popover, a reaction on the newest message, the message menu, empty and archived channels, and the voice dock. It also covered both languages, compact spacing and neutral initials. A second pass covered the settings window, 20-point text, the pointer over the message controls, right click and Control-click, text selection, and the picker for all emoji. Five faults were fixed:

- The message menu button had the violet tint instead of the gray of its neighbor.
- The gutter time sat slightly below the first line of text, and above it at 20 points. It now shares the line's baseline at every text size. The iOS build passed after this change but was not run again.
- A right click on message text opened the system's text editing menu. It now opens the message menu, and dragging still selects text.
- The accessibility label of the time used the system clock format instead of the one on screen. This also applied to iOS, whose build passed after the change but was not run again.

GPUI was checked on screen on Windows in three rounds, in Polish and English, at 1200 × 800 and 640 × 600. The last round ran commit 90b2761, and then the three fixes that followed it, in the real Windows window at 200% display scaling. While the Remote Desktop session was disconnected, the same commits were checked as a Linux build with a software renderer at 100%. The checks covered joining, sending, editing and deleting messages, reactions, unread marks, archived and empty channels, the roles view, appearance choices, the channel drawer and the voice dock. These faults were fixed and seen fixed on screen:

- A right click on a message opened nothing. It now opens the message menu, except on the message being edited, where only the text field has a menu.
- The message menu button moved right in archived channels, and the voice icons were clipped.
- English used the 24-hour clock, and the sidebar did not mark archived channels.
- The quick reaction panel had an empty strip.
- A workspace error appeared twice and could not be dismissed.
- Enter submitted only the password field. It now submits every entry field, once.
- Editing a message, and the draft restored after it, started with the caret before the text.
- The menu of a text field stayed in English in Polish, as did the roles search placeholder after a language switch.
- The top and bottom edges of a form field ignored clicks.

On Linux and on Windows, formatting and Clippy passed and 56 tests passed with one ignored.

Four small GPUI faults stayed open after these rounds. The [follow-up](#gpui-follow-up-2027-01-01) fixes them.

Not verified: sending, editing, deleting and leaving a call, and Cut, Copy and Paste from the text field menu, were not all repeated in the Windows window; they passed in the Linux build. Also not verified: opening a link in a message on macOS after the right click change; tablets, physical devices, haptics, TalkBack and VoiceOver, physical audio, and display scaling other than GPUI at 100% and 200%. New messages do not animate on native clients.

### GPUI follow-up, 2027-01-01

Work on `fix/client-ui-followup` above `19e8c6c` fixed the four faults left by the native refinement:

- Escape takes back an open edit, which restores the draft, and the question before a deletion or before closing a poll. A menu opened above them closes first. An edit that is being sent stays open.
- The audio menu marks the devices of the call, also before the first choice. WebRTC lists the system default first on Linux, so that entry is marked. On Windows it does not tell which device is the default, so the menu shows a marked "System default" entry that cannot be chosen.
- The tooltip of an unread archived channel tells both states. The second tooltip used to replace the first.
- Every text field opens the app's own menu by a right click on its text, padding or border, and takes the focus. It replaces the menu of the component library, which ignored the edges, had English labels in the search field and opened behind a dialog on Linux. On Windows it also replaces the system menu.

On Ubuntu 26.04 arm64 with Clang 21 and Rust 1.100.1, formatting, Clippy with warnings denied and the debug build passed, and 84 tests passed with one ignored. The debug build then ran under Xvfb with software rendering at 1200 × 800 and 640 × 600 against a disposable installation. These cases were checked on screen:

- Escape in an edit, in the text menu above it, and in the questions before deleting a message and closing a poll.
- The text menu in the new channel dialog, the search field, the message box and a message edit, also on their edges. It does not open over the buttons in the message box. The check used Select all in the dialog, and Cut and Paste in the search field.
- The tooltip in English.
- The audio menu with virtual PulseAudio devices. The marks followed a change of speakers and stayed after rejoining, and the microphone recorded from the marked source.

The question before deleting a message, the tooltip and the audio menu were checked before the last rework of the text menu, which did not change them.

On Windows 11 x64 at 125% display scaling, with Rust 1.100.1 and MSVC 14.44, formatting, Clippy with warnings denied and the debug build passed, and 84 tests passed with one ignored. The first build stopped because the path of the WebRTC headers exceeded 260 characters; a short junction to the same SDK solved it. The debug build was checked on screen in two rounds:

- The first round passed for the dialogs, Escape, the audio menu, the tooltip and the layouts, and for the text menu in all fields except the message box and the message edit, where the edges opened no menu. The audio menu ran with one physical microphone and output: the "System default" entry was marked before a choice, and the chosen devices stayed marked after rejoining.
- The second round used the corrected message box. The menu opened on the text, padding and border of both fields, all four actions worked, and none opened over the buttons. Escape and saving an edit worked, and the message menu still opened.

Later changes on the same branch, checked on 2027-01-02:

- The panel that names the voters of a poll closes first on Escape. It and the reaction picker also close when their message is deleted or scrolled out of view, or the channel changes, and the panel when the last vote is withdrawn. An open panel without its button would hold back the search.
- Devices that share a name are told apart by the number that Linux gives them, so a refresh or a new connection keeps the choice, and the audio menu marks only the device in use. Two such devices cannot be told apart after the system renumbers them.
- Clippy also requires a safety comment on unsafe blocks and a reason on lint exceptions.

With these changes, formatting, Clippy with warnings denied and the debug build passed on both systems, and 88 tests passed with one ignored. On Windows, the voters panel, the reaction picker, the audio menu, the text menu and Escape passed on screen in Polish, with a second participant who deleted the poll and withdrew the vote. On Linux these changes were not repeated on screen. Devices that share a name are covered only by unit tests.

Known and left unchanged: a right click beside selected text clears the selection, so Cut and Copy are then disabled. This comes from the component library. A left click on the label inside an empty poll option did not focus it on Windows.

Not verified: Wayland, macOS, a release build, audible sound on physical devices, moving the mark between several physical devices, unplugging a device in use, and display scaling on Windows other than 125%.
