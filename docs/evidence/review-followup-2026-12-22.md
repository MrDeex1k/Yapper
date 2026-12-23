# External review follow-up on 2026-12-22

An external review listed eight findings. This record covers the fixes for findings 1, 2, 3, 4, 5, 7, and 8 on the `fix/review-improvements` branch.

## Changes

- **Drafts (1).** On Web, text edited while a message is being sent stays in the composer after the send succeeds.
- **Password reset audit (2).** The server commits the audit record before it asks AUTH, then stores the result. A lost answer or a crash leaves the outcome `unknown`, and a refusal is `failed`. A disconnecting owner no longer interrupts the reset. The audit lists in Web, Android, iOS, and macOS show both outcomes in English and Polish. The new `moderation_audit.outcome` column defaults to `completed` for existing records.
- **Evicted timelines (3).** Web stops the requests of a channel that leaves its in-memory cache.
- **Maintenance checks (4).** While an operator command holds the lock, `check` names the skipped checks instead of printing that all passed. It keeps their earlier problems open, so no false recovery alert is sent. State files from earlier versions remain readable.
- **Session checks (5).** The server asks AUTH once for connections that share an account and session. AUTH still gets one request per distinct session.
- **Timeline updates (7).** Web no longer renders again after an empty batch of changes. Long message lists are not virtualized.
- **Community refresh (8).** On Web, a failed refresh is retried and shows its own error. A stale answer cannot replace a newer one.

Finding 6 was left unchanged.

## Results

| Check                                       | Result                                                                                                                                                                                                           |
| ------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pnpm check:full`                           | Passed. Go: 90 passed, 2 allowed skips. The first run failed because an existing test expected the old number of audit records; failed resets now leave records too, so the expected number changed from 5 to 7. |
| Browser E2E                                 | 27 of 27 passed in Chromium, Firefox, and WebKit on a fresh stack.                                                                                                                                               |
| Web unit tests                              | 35 passed. The three new conversation tests fail with the old code.                                                                                                                                              |
| Kotlin shared tests and Android debug build | 28 tests passed, including the audit outcomes. The build passed.                                                                                                                                                 |
| iPhone/iPad simulator and macOS builds      | Passed. The iOS command in the mobile README failed at linking for x86_64, which the shared framework does not support. It now sets `ARCHS=arm64`.                                                               |
| `check` with a held lock                    | Ran the command twice against a local alert receiver. The first run reported problems. The second, with the lock held, named the skipped checks, sent no alert, and kept the problems in its state.              |

## Not verified

- The outcome text on screen in any client.
- A password reset interrupted by stopping the server or AUTH in a running installation. Tests simulate the lost answer and the disconnect.
- `check` during a real backup or update of a running installation.
- The effect of the session and timeline changes on load. No measurements were made.
