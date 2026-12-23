# Contextual server management plan

**Status:** Implemented in Web, Electron, Android, iOS/iPadOS, macOS, Windows/Linux GPUI, and the terminal. Platform acceptance is tracked in [Validation](../evidence/contextual-server-management.md). This plan follows the [Stage 2 administration follow-up](stages-0-4.md#channel-and-moderator-administration-follow-up).

## Channel management on Web

**Visual thesis.** A quiet, dark workspace with compact channel rows, clear selection, and a single accent that draws the eye to the current channel and its primary action.

**Layout.** The conversation sidebar stays the entry point for quick actions. Each channel's ellipsis offers Rename, Move to category, Move up, Move down, and Archive as applicable to that channel. Owners also see Delete permanently in a separate group. Rename opens a focused editor, Move to category opens a picker, and each confirmation names the affected channel. Archived channels remain findable in management even when omitted from the conversation sidebar. Category ellipses expose category-specific rename and ordering actions.

The server menu opens **Manage channels** for creating and organizing the catalog. On wide screens, use one flat, two-column panel with a grouped list of text, voice, and archived channels on the left and the selected channel's name, type, category, and applicable controls on the right. Use existing typography, color tokens, icons, and dividers. Put the creation action above the list and Save beside the fields when an edit is pending. On narrow screens, use a full-height sheet that opens to the list and replaces it with the selected item's details. Back returns to the same list position. Preserve unsaved edits with the existing guard. Keep archival and deletion confirmations and explain their distinct effects on channel access and history.

**Interaction.** Reveal the ellipsis on row hover and keyboard focus on pointer layouts. Keep it visible and tappable on touch layouts. Open the menu on click, tap, or keyboard activation and preserve row context-menu access. Use a short opacity transition with a slight offset for the anchored menu, and a short sheet transition on narrow screens. Honor reduced motion and keep focus predictable when a menu opens, a dialog closes, or an action removes its row. Use Base UI menu and dialog behavior for keyboard navigation. Add localized labels that include the selected channel or participant name.

## Permissions

The fixed roles have the following permissions.

| Action                                                              | Who can perform it                                                                   |
| ------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| Create, rename, categorize, reorder, and archive channels           | Owner and moderator                                                                  |
| Create, rename, and reorder categories                              | Owner and moderator                                                                  |
| Permanently delete a channel, manage invitations or server settings | Owner                                                                                |
| Provision an account, grant or revoke moderator                     | Owner                                                                                |
| Force microphone mute or remove someone from a voice channel        | Owner for eligible participants and moderators. Moderator for eligible participants. |

Apply the same rules to the server menu, per-row menus, and HTTP endpoints. Change the catalog authorization in Go at the transaction boundary and keep an explicit owner check for deletion. Refresh catalog and permission-dependent views on the existing catalog and membership events. Recheck eligibility on submission so open menus and editors handle a role change, archival, or deletion between selection and submission. Keep current WebSocket and catalog response formats compatible with older clients. [Product roles](../product.md#roles-and-administration), [catalog contract](../contracts.md#channel-catalog), [identity and authorization](../architecture.md#identity-and-authorization).

## Participant actions and roles

- Give each voice participant an ellipsis that offers **Force microphone mute** or **Lift forced microphone mute** when authorized. Show the resulting state and label forced mute as server-wide until lifted. Keep personal volume in its own group. Reuse the target-specific action menu in the chat author entry point for actions that apply outside a voice room.
- Add **Remove from voice channel** to the live participant row. Use a dedicated server action scoped to the selected participant, channel, and current media session. Authorize it with the existing staff hierarchy, then revoke the matching grant and audit the action in the same transaction. Follow the existing durable LiveKit cleanup pattern, scoped to the revoked identity. A retry or a stale row must leave a newer grant intact. Keep the member's text session connected and allow a deliberate rejoin under current permissions. Keep **Disconnect from server** as the separately labeled existing server-wide action in general moderation. [Current moderation contract](../contracts.md#membership-and-moderation), [media admission and moderation](../architecture.md#media-admission-and-moderation).
- The owner-only **Members and roles** view searches the paginated directory by nickname or participant UUID and filters by current role. The nickname, current role, and participant UUID identify each result, including accounts with the same nickname. The view offers Grant moderator for eligible registered participants and Revoke moderator for eligible moderators. The directory excludes the owner, guests, and banned accounts. Account provisioning is a separate action that returns the effective role. The directory refreshes after role changes. [Current membership contract](../contracts.md#membership-and-moderation).

## Implementation sequence

1. **Server and contract.** Extended catalog authorization, added voice-room removal, and introduced an owner-only directory of eligible accounts with search and stable pagination.
2. **Web and Electron renderer.** Added channel and participant row actions, the catalog panel, and the role directory. The controls use English and Polish labels, confirmations, status messages, and errors.
3. **Native clients.** Android, iOS/iPadOS, macOS, and Windows/Linux GPUI use the same contract through their platform menus and detail views. The terminal uses the shared contract through its keyboard administration menu and temporary staff sign-in.

## Acceptance checks

| Area                  | Evidence to record                                                                                                                                                                                                                                                                                |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Catalog permissions   | Owner and moderator can organize and archive channels. A moderator's direct permanent-delete request and a participant's direct catalog mutations receive `403`. Demotion while an editor is open takes effect on the next submission.                                                            |
| Channel workflows     | A row action updates the targeted channel even when a different channel is open. Test moving across categories, moving at list boundaries, archived voice channel discoverability, channel changes from a second session, and focus after deletion.                                               |
| Participant workflows | Force mute and unmute affect subsequent voice grants. Voice removal preserves the text session and allows a manual rejoin. Test stale targets after a room switch or a same-room rejoin, revoked grant replay, and a LiveKit removal retry while the participant joins a different room.          |
| Role management       | Search finds eligible accounts beyond the first page and distinguishes duplicate nicknames. Guests, banned members, and the owner are excluded from eligibility. A stale role selection is rejected when the actor or target is no longer eligible. Provisioning retries preserve effective role. |
| Web access            | Verify EN/PL labels and errors, keyboard focus return and navigation, touch targets, narrow and wide layouts, long names, reduced motion, and busy or failed submissions in a browser.                                                                                                            |
| Native clients        | On each supported staff client, verify permission visibility, targeted actions, channel refresh, and voice removal.                                                                                                                                                                               |

Run `pnpm check`, `pnpm test:integration`, relevant Go race tests, and Web browser scenarios when implementing. Exercise voice removal with real LiveKit and verify the desktop/mobile behavior on each platform as it ships. Record results and unverified behavior in [Validation](../validation.md#functional-and-authorization-scenarios).
