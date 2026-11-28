# Contextual server management plan

Start with Web and the shared server contract. The Electron shell uses the Web renderer. Roll out the same permissions and action scopes to the native staff views once the Web workflow is verified. This plan follows the [Stage 2 administration follow-up](implementation-plan.md#channel-and-moderator-administration-follow-up).

## Channel management on Web

**Visual thesis.** A quiet, dark workspace with compact channel rows, clear selection, and a single accent that draws the eye to the current channel and its primary action.

**Layout.** The conversation sidebar stays the entry point for quick actions. Each channel's ellipsis offers Rename, Move to category, Move up, Move down, and Archive as applicable to that channel. Owners also see Delete permanently in a separate group. Rename opens a focused editor, Move to category opens a picker, and each confirmation names the affected channel. Archived channels remain findable in management even when omitted from the conversation sidebar. Category ellipses expose category-specific rename and ordering actions.

The server menu opens **Manage channels** for creating and organizing the catalog. On wide screens, use one flat, two-column panel with a grouped list of text, voice, and archived channels on the left and the selected channel's name, type, category, and applicable controls on the right. Use existing typography, color tokens, icons, and dividers. Put the creation action above the list and Save beside the fields when an edit is pending. On narrow screens, use a full-height sheet that opens to the list and replaces it with the selected item's details. Back returns to the same list position. Preserve unsaved edits with the existing guard. Keep archival and deletion confirmations and explain their distinct effects on channel access and history.

**Interaction.** Reveal the ellipsis on row hover and keyboard focus on pointer layouts. Keep it visible and tappable on touch layouts. Open the menu on click, tap, or keyboard activation and preserve row context-menu access. Use a short opacity transition with a slight offset for the anchored menu, and a short sheet transition on narrow screens. Honor reduced motion and keep focus predictable when a menu opens, a dialog closes, or an action removes its row. Use Base UI menu and dialog behavior for keyboard navigation. Add localized labels that include the selected channel or participant name.

## Permissions

This follow-up proposes the following permissions for the fixed roles.

| Action                                                              | Who can perform it                                                                   |
| ------------------------------------------------------------------- | ------------------------------------------------------------------------------------ |
| Create, rename, categorize, reorder, and archive channels           | Owner and moderator                                                                  |
| Create, rename, and reorder categories                              | Owner and moderator                                                                  |
| Permanently delete a channel, manage invitations or server settings | Owner                                                                                |
| Provision an account, grant or revoke moderator                     | Owner                                                                                |
| Force microphone mute or remove someone from a voice channel        | Owner for eligible participants and moderators. Moderator for eligible participants. |

Apply the same rules to the server menu, per-row menus, and HTTP endpoints. Change the catalog authorization in Go at the transaction boundary and keep an explicit owner check for deletion. Refresh catalog and permission-dependent views on the existing catalog and membership events. Recheck eligibility on submission so open menus and editors handle a role change, archival, or deletion between selection and submission. Keep current WebSocket and catalog response formats compatible with older clients. [Product roles](product.md#roles-and-administration), [catalog contract](contracts.md#channel-catalog), [identity and authorization](architecture.md#identity-and-authorization).

## Participant actions and roles

- Give each voice participant an ellipsis that offers **Force microphone mute** or **Lift forced microphone mute** when authorized. Show the resulting state and label forced mute as server-wide until lifted. Keep personal volume in its own group. Reuse the target-specific action menu in the chat author entry point for actions that apply outside a voice room.
- Add **Remove from voice channel** to the live participant row. Use a dedicated server action scoped to the selected participant, channel, and current media session. Authorize it with the existing staff hierarchy, then revoke the matching grant and audit the action in the same transaction. Follow the existing durable LiveKit cleanup pattern, scoped to the revoked identity. A retry or a stale row must leave a newer grant intact. Keep the member's text session connected and allow a deliberate rejoin under current permissions. Keep **Disconnect from server** as the separately labeled existing server-wide action in general moderation. [Current moderation contract](contracts.md#membership-and-moderation), [media admission and moderation](architecture.md#media-admission-and-moderation).
- Add an owner-only **Members / Roles** view. Search across the paginated directory by nickname or account identifier and filter by current role. Show the nickname, current role, and an account handle where it is available through the trusted AUTH binding. Use a stable participant identifier with a copy action to distinguish accounts without a known handle. Show Grant moderator for eligible registered participants and Revoke moderator for eligible moderators. Keep the owner, guests, and banned accounts out of the eligible results. Keep account provisioning available as a separate action with its existing effective-role result. Reuse the existing role mutations and refresh the directory after changes. [Current membership contract](contracts.md#membership-and-moderation).

## Implementation sequence

1. **Server and contract.** Extend catalog authorization and add the voice-room removal action. Add owner-scoped eligibility and search to the directory with stable pagination and no credentials in the response. Update the product scope and versioned contract alongside their implementation.
2. **Web and Electron renderer.** Ship channel row menus and the catalog panel, then participant row actions and the Roles view. Reuse the existing mutation handlers and translations for equivalent actions. Add EN/PL keys for new labels, confirmations, status, and errors.
3. **Native parity.** Use the same contract in Android, iOS/iPadOS, macOS, and Windows/Linux GPUI as their staff administration entry points become available. Use each platform's menu and detail presentation. The terminal uses the shared contract through its keyboard administration menu and temporary staff sign-in. The implementation and outstanding platform checks are tracked in [Validation](validation.md#contextual-server-management).

## Acceptance checks

| Area                  | Evidence to record                                                                                                                                                                                                                                                                                |
| --------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Catalog permissions   | Owner and moderator can organize and archive channels. A moderator's direct permanent-delete request and a participant's direct catalog mutations receive `403`. Demotion while an editor is open takes effect on the next submission.                                                            |
| Channel workflows     | A row action updates the targeted channel even when a different channel is open. Test moving across categories, moving at list boundaries, archived voice channel discoverability, channel changes from a second session, and focus after deletion.                                               |
| Participant workflows | Force mute and unmute affect subsequent voice grants. Voice removal preserves the text session and allows a manual rejoin. Test stale targets after a room switch or a same-room rejoin, revoked grant replay, and a LiveKit removal retry while the participant joins a different room.          |
| Role management       | Search finds eligible accounts beyond the first page and distinguishes duplicate nicknames. Guests, banned members, and the owner are excluded from eligibility. A stale role selection is rejected when the actor or target is no longer eligible. Provisioning retries preserve effective role. |
| Web access            | Verify EN/PL labels and errors, keyboard focus return and navigation, touch targets, narrow and wide layouts, long names, reduced motion, and busy or failed submissions in a browser.                                                                                                            |
| Native parity         | On each supported staff client, verify permission visibility, targeted actions, channel refresh, and voice removal when that client adds the controls.                                                                                                                                            |

Run `pnpm check`, `pnpm test:integration`, relevant Go race tests, and Web browser scenarios when implementing. Exercise voice removal with real LiveKit and verify the desktop/mobile behavior on each platform as it ships. Record results and unverified behavior in [Validation](validation.md#functional-and-authorization-scenarios).
