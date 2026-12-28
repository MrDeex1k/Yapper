# Client interface improvements

**In progress, 2026-12-26.** This follow-up covers the communicator on Web, GPUI, SwiftUI, Android and the terminal. It leaves the landing page and existing release gates unchanged. See the [verification record](../evidence/client-ui.md) for completed work and open checks.

The audit used the [desktop](../assets/yapper-web.png) and [phone](../assets/yapper-web-phone.png) Web screenshots, client source and previous test records. The screenshots predate some features. Reproduce each issue on a current build before changing it. The [GPUI microphone clipping report](../evidence/conversation-feedback.md) is a recorded observation. Mobile crowding and difficulty finding channels are hypotheses to test.

## Design direction

- **Visual thesis.** Keep the graphite workspace, quiet separators, strong author names and restrained violet accent. Give conversation text the most space.
- **Layout.** Entry identifies the community and offers one primary action. Inside, keep channels beside the conversation on wide screens. On phones, reserve the main view for the channel title, history, composer and active call. Put administration and infrequent actions in contextual menus.
- **Interaction thesis.** Reveal actions on intent, preserve the reader's position during updates and use short transitions to explain where navigation and reactions came from. Audio and connection state must update immediately.

Follow the [product rules](../product.md), [client boundaries](../architecture.md#native-desktop-direction) and [development workflow](../development.md#required-skills-and-documentation). Keep the existing protocols, permissions, microphone policy and storage boundaries. Deliver Polish and English together, including errors, tooltips, shortcuts and accessibility labels. The terminal keeps its current feature set.

## Implementation checkpoints

Each phase has a pushed checkpoint. Checked boxes describe implemented work. Mixed implementation and verification tasks stay open until the remaining checks are recorded. The [evidence log](../evidence/client-ui.md) distinguishes local builds from device acceptance.

| Phase | Revision  | Remaining verification or refinement                                                               |
| ----- | --------- | -------------------------------------------------------------------------------------------------- |
| 0     | `8b587fb` | Matched native captures and first-use observations                                                 |
| 1     | `d86b4fe` | Physical audio, permissions, desktop scaling and long labels                                       |
| 2     | `6a64047` | Native assistive technology and menu dismissal during role changes. GPUI menu followed in phase 5. |
| 3     | `755084b` | Rotation, hardware keyboard, swipe behavior and split view on devices                              |
| 4     | `450dbb8` | Pagination and removal at group boundaries in each native client                                   |
| 5     | `e12dced` | Motion, speaker cues, typography and settings review on native devices                             |
| 6     | `3c725b8` | Restart, invalid preferences and reset on native clients                                           |

## Work sequence

Each numbered item can ship in separate client changes. Start with a small reference change, verify it, then apply the same behavior to the other clients. Keep the platform results separate. The proposed sizes, timing and grouping window are starting points for testing.

### 0. Capture the baseline and agree on shared rules

- [ ] Prepare one disposable community with guest, moderator and owner views, duplicate initials, long Polish names, an empty channel, an archived channel, unread messages, files, reactions and an active call. Include an edited message, a failed send and a history page boundary.
- [ ] Capture entry, restored session, channel list, chat, call, settings and reconnect states at the sizes below. Record successful and failed attempts to find a voice channel, mute, open audio settings, react and return to a draft without guidance.
- [x] Document semantic colors, text roles, spacing, focus, selected and disabled states, icon meanings and action order in one reference. Map these to Web CSS and Base UI, GPUI appearance, SwiftUI and Compose. Keep platform fonts and native menus. Map terminal roles to text and terminal colors.
- [x] Compare the existing [settings work](../evidence/settings-redesign.md) before extending it. Inventory which operations are available per role and surface. Preserve existing shortcuts and accessible alternatives.

**Exit when** each target has a baseline or a documented gap, and the same test data and action names are available for the next changes. Missing hardware leaves its acceptance open.

### 1. P0 — Make call controls predictable

- [ ] Fix GPUI first. Put channel and status above the control row in the desktop sidebar. Give status priority over a long room name. Test the default 1200 × 800 window and compact 640 × 600 layout in both languages.
- [x] Move Web's disconnect button to the end. Use microphone, deafen, audio settings, disconnect in that order wherever available. On narrow screens retain direct microphone and disconnect access. If deafen must move into audio settings, show its current state in the dock. Keep space between settings and disconnect. Preserve push-to-talk behavior.
- [ ] Compare Apple, Android and GPUI against this order. Show active, muted, deafened, listen-only, moderator-muted, permission denied, connecting and reconnecting states using text and icons where supported. Separate the current state from the action announced by the button. Distinguish speaking from merely having a live microphone, without relying on color alone.
- [x] Keep macOS menu bar controls synchronized with the window. In the terminal, keep room and voice status visible in both panes and show the applicable key bindings.

**Exit when** opening settings never leaves the call, status remains legible at large text sizes, and the displayed microphone state matches actual transmission. Exercise default muted entry, saved preferences, short and long reconnects around the ten-second boundary, forced mute, denied permission, room changes and supported push-to-talk modes. Verify actual audio with a second participant on physical devices.

### 2. P1 — Simplify message actions

- [ ] Start with Web and one narrow native phone. On pointer devices, reveal a compact action strip on hover or keyboard focus without moving text. Keep it open while a menu has focus. Support right-click where available and provide a named, keyboard-accessible menu trigger. Preserve text selection and browser link actions.
- [ ] On touch, offer long press and a visible overflow button. Include reactions, copy, edit, delete and permitted moderation actions. Preserve Android's existing copy path through the menu and Apple text selection. Keep the reaction list directly accessible. Put destructive actions last and retain confirmation.
- [ ] Keep author, time and edited state readable. Allow metadata to wrap before it crowds out the name. Restore focus after dismissal or deletion. Recheck permissions when a role, message or archive state changes while the menu is open.

**Exit when** a guest, moderator and owner can find every allowed operation using touch, keyboard and assistive technology where supported. Test a long nickname at 320 logical pixels, large text, file-only messages, archived reactions and a remote edit or deletion. No control depends solely on hover or a gesture.

### 3. P1 — Make mobile navigation easy to find

- [x] Replace the inline channel expander with a leading, labeled menu button and a side drawer on narrow Web, iPhone, iPad and Android windows. Show community, text and voice channels, unread marks, voice participants, profile and settings. Keep the active channel and call easy to identify.
- [ ] Close on selection, backdrop, Escape or system Back. Restore focus on dismissal. Prevent interaction with the covered chat. Preserve the draft, scroll position and call. Support swipe only where it coexists with browser history and system back gestures.
- [ ] Keep two columns on wide screens. Switch using available window width. Test Web and GPUI around 700 px and native mobile around 760 pt or dp. Preserve selection during rotation, split view and keyboard changes. Keep the existing compact GPUI layout unless its usability check identifies the same problem.

**Exit when** a first-time participant can find another channel, join voice, locate settings and return to the original draft without coaching. Compare missed actions with the baseline. Verify that opening the drawer alone never clears unread marks or shifts chat history.

### 4. P1 — Group consecutive messages

- [x] Use consecutive visible messages from the same participant ID in the same channel and local calendar day. Start with a five-minute maximum gap between adjacent messages. Break at date and unread separators, system notices and pending or failed sends. Never group by nickname.
- [ ] Show the avatar and author once per group. Keep each message independently addressable, with its own time available, accessible author, edit state, files, reactions and actions. Retain the full header on the first visible item when history starts mid-group.
- [ ] Use shared examples across clients. Recompute affected neighbors after pagination, deletion, retention, reconciliation or reconnect. Preserve the scroll anchor and avoid forced scrolling when reading older messages. In the terminal, keep author context visible when scrolling and fall back to explicit names where space or focus makes grouping ambiguous.

**Exit when** fixtures agree across clients at the time boundary, midnight and page boundaries. Test duplicate names, deletion of a group head and an incoming message while viewing older history. No change to message IDs, event handling or read positions is required.

### 5. P2 — Refine typography, identity, settings and feedback

- [ ] Limit long desktop prose to roughly 70–85 characters per line. Keep code, links, media and the composer usable at their available width. Tune author, timestamp and body spacing with actual Polish strings. Compare how many short messages fit before and after the change.
- [ ] Give initials a small palette of muted backgrounds with readable foregrounds. Define a stable mapping from a server-scoped participant ID with shared test examples. Keep names visible and reserve violet for selection and action. Use a consistent send glyph on graphical clients, with an explicit localized label.
- [ ] Separate personal, audio and server settings. Use grouped rows, one menu per object and destructive actions last. Keep the current server visible at entry, explain guest identity loss, preserve staff sign-in and distinguish invitation errors from network failures. Web already knows its server.
- [ ] Give empty channels one relevant next step. Distinguish loading, empty, offline, retrying and read-only views. Keep drafts and cached content visible during recovery. Avoid repeated announcements on every retry.
- [ ] Test hover at 100 ms, press at 80–120 ms, channel changes at 150 ms, menus at 150–180 ms, reactions at 180–220 ms and drawers at 220–280 ms. Animate only new arrivals at the live edge. Skip replay on hydration, pagination and reconnect. Respect reduced motion and system haptic preferences. Keep terminal updates immediate.

**Exit when** large text, long URLs, narrow windows and busy channels remain readable. Check contrast, focus visibility, message stability and reduced motion. Compare recordings on a slower phone and desktop. Remove effects that delay input or obscure state.

### 6. P3 — Optional appearance preferences

- [x] After testing the defaults, prototype local comfortable and compact spacing and an option for neutral avatars. Retain existing system text scaling. Preview changes in a sample conversation and offer reset to defaults.
- [ ] Store display choices locally using existing client preferences. Verify restart, invalid values and reset without touching credentials or audio settings. In the terminal, consider a compact shortcut footer instead of graphical preferences.

**Exit when** defaults work without configuration and each option solves an observed usability issue. Track optional work separately from P0–P2 acceptance.

## Platform work and acceptance

Apply the shared steps above to every applicable surface. Use the rows below for additional platform work and separate sign-off.

| Surface        | Implementation focus                                                                                                                                                                              | Verification                                                                                                                                                                                     |
| -------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| Desktop Web    | Start in `apps/web/src/voice-panel.tsx`, `message-history.tsx`, `main.tsx`, `style.css` and `packages/ui`. Preserve Base UI focus behavior and keyboard navigation.                               | Chrome, Edge, Firefox and Safari at 1200 × 800 and a wide viewport. Check 200% zoom, keyboard-only use, focus return and pointer menus.                                                          |
| Mobile Web     | Use the same Web components with touch controls, safe areas, a modal drawer and compact audio controls.                                                                                           | Safari on iPhone/iPad and Chrome on Android phone/tablet. Check 320 and 390 CSS px, landscape, virtual keyboard, back navigation and foreground voice. Record background limitations separately. |
| Windows GPUI   | Update `apps/desktop-gpui/src/app/view.rs`, `appearance.rs` and `chat_view.rs`. Check inactive windows, scroll behavior and edge menus.                                                           | Windows at 100%, 125%, 150% and 200% scaling. Verify keyboard, mouse, compact layout and the microphone clipping regression.                                                                     |
| Linux GPUI     | Share Windows layout and tests. Verify desktop font fallback, popup placement, clipboard, focus and audio routing.                                                                                | Record distribution and session. Check X11 and available Wayland sessions separately, including fractional scaling where available. Record global shortcut limitations.                          |
| macOS          | Use `apps/apple/macos/MacApp.swift` and shared chat views. Keep glass limited to controls. Add native contextual menus, focus and hover feedback.                                                 | Check 620 × 440 minimum and wide windows, keyboard, VoiceOver, text scale, menu bar calls with window closed and audio device changes.                                                           |
| iPhone         | Use `apps/apple/shared/Workspace.swift` and shared settings. Add native context menus, dismissal gestures and restrained haptics for deliberate actions.                                          | Small and large phones, Dynamic Type, VoiceOver, keyboard, rotation, call interruption and physical haptic feedback.                                                                             |
| iPad           | Reuse SwiftUI with adaptive sidebar, pointer support and hardware keyboard shortcuts.                                                                                                             | Split View and live resizing across 760 pt, both orientations, trackpad, keyboard and a call during layout changes.                                                                              |
| Android phone  | Work in `apps/mobile/android/.../MainActivity.kt` and related Compose views. Use native bottom sheets, touch feedback, system Back and keyboard insets.                                           | Small and large phones, TalkBack, enlarged fonts, gesture navigation, permission denial and audio route changes.                                                                                 |
| Android tablet | Reuse Compose views with side-by-side navigation and hardware keyboard support.                                                                                                                   | Multi-window resizing across 760 dp, rotation, pointer, keyboard shortcuts and preserved drafts during calls.                                                                                    |
| Terminal       | Update `apps/terminal/src/app.rs`, `launcher.rs` and `shortcut_view.rs`. Prioritize current actions, keep F2 discoverable and retain remapped keys. Preserve read-only reactions and file saving. | macOS, Linux and Windows PTYs at 38, 58, 76 and 112 columns. Check resize, Polish labels, wide emoji, minimal color, focus, voice status and shortcut persistence.                               |

## Checkpoints and resuming work

Use the dedicated branch `feat/improve-client-ui` for phases 0–6. After each phase, record the checks, open items and next step, commit the phase separately with an English title including its number, and push to `origin/feat/improve-client-ui`. Verify that the remote branch points to the local commit before starting the next phase.

For long phases, also commit and push coherent intermediate changes by platform. Mark partial work explicitly and leave unfinished tasks unchecked. To resume, compare the remote head with local history and the working tree, then continue from the first outstanding task. Preserve unpushed work and never force-push checkpoints. Squash only at final merge.

## Delivery and evidence

1. Land the baseline and shared rules first. Address GPUI clipping and Web control order independently. Follow with message actions, navigation and grouping in separate changes so each regression can be isolated. Validate each change on its own target before carrying it to the next.
2. Run the [local checks](../development.md#local-verification) for each affected client. Web changes require formatting, lint including `@shadcn/lint`, type checks, translation parity, tests, builds and relevant browser scenarios. Run Rust formatting, Clippy and tests for GPUI and terminal, Gradle tests, lint and builds for Android, shared mobile tests and Xcode builds and interaction checks for Apple targets.
3. For each phase and platform, record revision, build, OS, device, viewport, language, role, steps, result, sanitized evidence and limitations in a report linked from [Validation](../validation.md#client-interface-acceptance). Distinguish automated, emulator and physical-device results. Mark each row passed, failed, unverified or inapplicable with a reason.
4. Repeat the baseline tasks with participants who have not seen the changes. Record accidental disconnects, missed controls, help requests and lost context. Resolve regressions before signing off a platform. Keep optional personalization separate.
5. If a change breaks a call, permission check, draft, reading position or keyboard access, revert that isolated presentation change and repeat its scenarios. No server rollout or database migration is planned.
