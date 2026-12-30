# Message search evidence

The checks below ran while the search schema was still a separate migration, 0007. The seven migrations were then merged into `0001_schema.sql`, because no installation exists. On 2026-12-28 `pg_dump` of a database from the seven files and of one from the merged file gave the same output, including the initial rows. `pnpm check:full` passed with the merged file. The times and the update from schema version 6 describe the earlier files.

## Server

Measured on 2026-12-28 on macOS/arm64, with the pinned `postgres:19.0-alpine` (aarch64 Linux musl, GCC 15.2.0), through the non-superuser application connection. A check before implementation confirmed public-schema `pg_trgm` installation, Polish/Cyrillic trigrams, and an indexed `LIKE '%kanal%'`.

The measurement used a new per-test schema and dropped it afterwards. It did not migrate or change the shared application's schema or messages. A schema at version 0006 held 200,000 live messages split alternately between two channels (100,000 each), one author, and 20,000 attached file names. Bodies contained `frequentword` in every message, `rareword` every 10,000th message, `olderword` only in the older 100,000 messages, and `fivepercentword` every 20th message. `absentword` occurred nowhere. Attached names contained `frequentword` and every 1,000th name also contained `rareword`. The per-channel sample contained all 20 rare matches and all 20,000 attachments because those sequences were even. `ANALYZE` ran after migration. These are individual local measurements, with warm caches after data creation; they are not cold-storage or concurrent-load percentiles.

Migration 0007 took **720.278 ms** on the populated schema. GIN index sizes were **10,559,488 bytes** (`messages_search`) and **1,130,496 bytes** (`attachments_search`).

Elapsed store reads include the transaction, both sources, merging, and excerpts:

| Probe rows | Scope   |     Rare |  Frequent |   Absent | Older half only |  About 5% |
| ---------- | ------- | -------: | --------: | -------: | --------------: | --------: |
| 256        | channel | 6.683 ms | 72.527 ms | 2.558 ms |      303.453 ms |  2.709 ms |
| 256        | all     | 5.288 ms | 73.032 ms | 2.452 ms |      320.900 ms | 48.300 ms |
| 2000       | channel | 9.336 ms | 71.120 ms | 7.344 ms |      323.528 ms |  2.646 ms |
| 2000       | all     | 9.126 ms | 72.586 ms | 7.326 ms |      333.080 ms |  3.081 ms |

The selected 2,000-row probe avoids the complete text GIN scan for both frequent and 5% matches. Compared with 256 rows, it adds roughly 4–5 ms for rare or absent words but reduces the all-channel 5% case from 48.300 to 3.081 ms. The adverse older-half distribution still uses the complete query: 323.528 ms per channel and 333.080 ms globally. Later pages at `before=100000` with the selected probe and the frequent word took 65.383 ms (channel) and 67.500 ms (all).

Before the bounded probe, the original separate GIN reads on 200,000 messages and 20,000 files took **545.890 ms** per channel and **586.741 ms** globally for the frequent word, exceeding the 500 ms gate. Raising expression-index statistics to 1,000 did not fix that (583.730 and 582.409 ms). That statistics alteration was experimental and is not in the migration. The bounded probe is an approved plan change; matching, cursors, and the 26 unique candidates per source are unchanged. A regression compares complete and probed pages for matches inside, outside, and across the probe boundary, including duplicate file matches and later cursors.

`EXPLAIN (ANALYZE, BUFFERS)` measured these plans for the selected probe. Times below are statement execution times, separate from the elapsed reads above:

| Scope   | Word            |    Probe | Complete text query | File query |
| ------- | --------------- | -------: | ------------------: | ---------: |
| channel | rareword        | 4.650 ms |            0.513 ms |   0.220 ms |
| channel | frequentword    | 0.120 ms |          549.210 ms |  72.507 ms |
| channel | absentword      | 5.124 ms |            0.113 ms |   0.115 ms |
| channel | olderword       | 5.376 ms |          306.550 ms |   0.069 ms |
| channel | fivepercentword | 0.661 ms |           45.246 ms |   0.106 ms |
| all     | rareword        | 4.494 ms |            0.475 ms |   0.236 ms |
| all     | frequentword    | 0.108 ms |          607.273 ms |  73.356 ms |
| all     | absentword      | 5.174 ms |            0.111 ms |   0.129 ms |
| all     | olderword       | 4.595 ms |          326.903 ms |   0.077 ms |
| all     | fivepercentword | 1.186 ms |           44.009 ms |   0.111 ms |

The ordered probe's measured shape was `Limit → Subquery Scan (folded LIKE filter) → Limit 2000 → Index Scan Backward using messages_pkey`, with live-body and channel predicates inside the bounded read. There was no sort inside the probe. Later-page plans kept `sequence < 100000` as an `Index Cond`. The complete text plans used `Bitmap Index Scan on messages_search → Bitmap Heap Scan → participant/channel joins → top-N Sort → Limit 26`. File plans used `Bitmap Index Scan on attachments_search → Bitmap Heap Scan → messages_id_key lookup → participant/channel joins → Sort → Unique → Limit 26`, so multiple matching names cannot consume the candidate limit. Frequent file queries sorted 20,000 matches (external merge); rare file queries sorted 20. Empty searches visited the GIN indexes without message lookups. Each word has its own escaped `LIKE` predicate joined with `AND`; query values never enter SQL source text.

### Checks

On 2026-12-28 `pnpm generate:api`, `pnpm check:api`, `pnpm test:server` (with `-race`), `pnpm check`, and `./scripts/check-go-analysis.sh` passed.

The tests cover Polish and NFC folding, literal wildcards, file deduplication, pagination across both sources, removed and expired messages, deleted channels, rejected queries, excerpts, HTTP 400, 403, and 429, and separate limits for each participant. The timeline tests use 120 messages and cover middle, first, last, and deleted targets, reading forward without gaps, and requests with several cursors.

Not verified yet: backup and restore, an update of an existing installation, ingress and database logs of a deployment, the full container acceptance, and the native clients.

## Web

Checked on 2026-12-28 on macOS arm64, on `feat/message-search` above `64de733`, with React 19.3.1, Base UI 1.10.0, Bun 1.5.0, Node 26.15.1, and Flashwright 1.64.1-flashwright.19. The browser fixture used PostgreSQL 19.0 and the pinned application services on loopback.

The 75 Web tests passed. Coverage includes both lower-revision cases at the final forward page, a retry after a failed change read, a creation event received while that page is loading, change bounds, suspended read reports through visibility and reconnect paths, overlapping targets across channels, live-cache preservation and promotion, returning after a send, target focus and highlight, the position of the missing-message notice, results of channels no longer listed, retry only for errors that can pass, explicit search submission, stale responses, search states, pagination failure without lost results, and semantic marks containing literal text. Search state survives closing the dialog and stays out of browser storage.

`pnpm test`, `pnpm check`, `pnpm lint`, `pnpm format`, and `pnpm format:check` passed. The focused Web test and type-check commands passed. The build reports its existing large-chunk advisory.

`pnpm test:e2e` passed all 45 cases in Chromium, Firefox, and WebKit. The new case finds a message with 105 newer messages in another channel, opens and focuses it, reaches the newest page, and sends a reply. It also opens a target near the end of an uncached channel, opens a target that is already loaded, and checks that returning to the newest messages without cached history lands at the bottom. It repeats in Polish at 390 px with keyboard input, including ArrowDown selection and PageDown pagination. It checks dialog overflow, no search request while typing, and one request after Enter.

The interface adds arrow-key result navigation and an explicit forward-page button alongside automatic paging. Extra copy keys are `searchLoading` ("Searching…" / "Szukanie…") and `loadNewer` ("Load newer messages" / "Wczytaj nowsze wiadomości").

Not verified: screen readers, physical phones, manual reduced-motion inspection, or manual scroll-anchor inspection. Native search clients and the operational acceptance in Task 8 remain outside this Web check.

## GPUI

Checked on 2026-12-28 on macOS arm64 with Rust 1.101.0, GPUI 0.3.0 and gpui-component 1.1.0. The supported application deliberately rejects macOS builds. An untracked local harness enabled the same source modules on macOS, with the repository dependency lock retained except for macOS-only resolution. Its Cargo check (also with the pinned Rust 1.100.1), clippy with warnings denied, and unit tests passed (71 passed, one existing voice integration test ignored; the tests also ran with Rust 1.100.1). Of the 15 added chat, search, and search transport tests, 13 also passed when run one at a time. The harness commands were `cargo check --tests`, `cargo clippy --all-targets -- -D warnings`, and `cargo test`, each with `--offline --manifest-path .tmp/gpui-check/Cargo.toml`. `cargo fmt --check` and `pnpm format:check` passed.

Tests cover bounded changes, a creation during the final forward page, both revision rewind cases, pending catch-up after a failed read, read suspension with previously seen live messages retained for reporting, stale targets and queries, composer text, files and edits, missing-target placement, target positioning near the end, returning to uncached newest history, a send completing after opening history, hidden removed channels, an unchanged reading position after leaving a channel without an opened result, the new-message dot, blocked opening over another panel, invalid queries without retry, failed pagination without lost results, and explicit submission with memory-only state.

The local loopback fixture showed the panel and opened history in English and Polish. Header activation, Ctrl+K, typing followed by Enter, arrow-key selection, target highlighting, retained results, and Escape returning focus to an unchanged composer were checked. The panel occludes the conversation's pointer controls; highlights are static. Later corrections were not checked on screen: the year in result dates, closing the panel when a channel or the role list opens, and leaving keys to a dialog above the panel.

### Windows

The client was also checked on Windows on 2026-12-28 at `41802a9`, against a disposable server. The build, `cargo fmt --check`, and clippy without warnings passed, and 71 tests passed with one ignored. These cases worked: opening and closing the panel, its hint and empty state, result dates, opening results with the arrow keys and with a click, loading newer messages with the button, the dot and the unread mark, returning to the newest messages, closing the panel from the role list and from a chosen channel, and the notice about a deleted target.

The check found three defects:

- scrolling the history with the mouse wheel closed the application, because the scroll handler read the list while the list was borrowed;
- Ctrl+K stopped working after the focused button disappeared, for example after "Back to newest";
- opening the channel list in a narrow window left the search panel open.

They are fixed in `00ddeb3`, which also places the hint and the empty state directly below the search scope. With these changes, clippy and the tests passed in the macOS harness (72 passed, one ignored). A new test covers the choice of when to load more messages. It does not reproduce the crash, which needs a real scroll event.

A second check on Windows at `96db769` confirmed the three fixes. The build, formatting, and clippy passed, with 72 tests passed and one ignored. With more than 150 messages, the wheel loaded pages in both directions, in a normal channel and in an opened result. The texts fit at 560 × 480 and 1200 × 800 in both languages.

That check found one more defect: with the panel open and the focus outside its field, Ctrl+K did not return to the field. It was fixed in `583126e` and checked on screen on Windows, where the build, formatting, clippy, and tests passed again. Esc then returned the focus to the message field.

One limit remains: when a single large wheel movement lands exactly at the top, the older page loads on the next movement.

### Remaining checks

`scripts/check-rust.sh` without arguments returned its usage (exit 2). All four documented modes were attempted: `geiger`, `mutants`, and `kani` could not run because their Cargo tools are absent; `miri` could not run because the pinned nightly lacks its Miri component. The complete script verification therefore did not pass. Linux, screen readers, and native accessibility focus were not checked. The local harness does not establish support for macOS or replace Windows and Linux acceptance.

## Android and iOS

Checked on 2026-12-28 on macOS arm64. The 63 shared tests passed on the Android host and on the iOS simulator. `:android:assembleDebug`, `:android:lintDebug`, and the Debug builds of the `Yapper` and `YapperMac` schemes passed.

The shared tests cover the window rules, a second result chosen before the first has loaded, a target that is already loaded, bounded changes, the retry of a failed final change read, and clearing the search on sign-out.

Both applications ran against a local fixture with 150 messages, Android in English on a Pixel 9 emulator and iOS in Polish on an iPhone 18 Pro simulator. The fixture has no event connection. These cases were checked on both:

- typing sends no request, and submitting sends one;
- a result in another channel opens with the target highlighted, and the highlight clears;
- reading up or down loads further pages without moving the visible messages;
- a deleted target shows the notice between its neighbours;
- a target near the end stays in view;
- returning to the newest messages lands at the bottom;
- an empty result and a rejected query show their texts, the latter without a retry button.

On Android, the reading position also survived a rotation in both directions. On iOS, the check found that the list draws rows before they are visible, which loaded a newer page as soon as a result opened. Page loading now follows the scroll position, in the ordinary history too.

Not verified: TalkBack, VoiceOver, large text, reduced motion, physical phones, a real server, Android in Polish, and iOS in English.

## macOS

Checked on 2026-12-28 on macOS arm64. The smoke test passed against a disposable server built from this branch. It covers the window rules, a second result chosen before the first has loaded, and a message from another person that arrives while an older part of the history is open. The Debug build of the `YapperMac` scheme passed.

The application ran against the same server. These cases were checked in Polish:

- ⌘F opens the search with the cursor in the field, and Escape closes it without moving the conversation;
- a short query and a query without matches show their texts, and matches are bold and underlined;
- the arrow keys with Return, and a click, open a result;
- a target outside the loaded history appears in the middle, highlighted;
- scrolling down loads newer pages up to the end;
- a new message shows the dot and marks the channel as unread, and returning to the newest messages clears both.

In English, the texts fit in the smallest window, and "Show more results" added the second page. The check found that result dates followed the language of the system. They now follow the language chosen in Yapper.

The check also found that a message arriving behind an open result did not mark its channel as unread in the mobile and GPUI clients. Both are fixed. A shared mobile test covers it, and it was not checked on screen there.

Not verified: VoiceOver, large text, reduced motion, ⌘F over another dialog, the notice about a missing message on screen, and search with a closed window.

## Terminal

Checked on 2026-12-28 on macOS arm64. The 61 tests passed with the pinned Rust 1.100.1. `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` passed with the stable toolchain, because the pinned one has neither component. `scripts/check-rust.sh` did not run: it checks `crates/voice-policy` with Cargo tools that are not installed here.

The tests cover the window rules, a second result chosen before the first has loaded, the notice about a missing message, and saved preferences without a search key.

The application ran in a pseudo-terminal against a disposable server built from this branch, with a temporary session. In Polish at 80 × 24, these cases were checked:

- the footer fits with the added shortcut, and a short query shows its hint;
- a result in another channel opens with the messages around it, highlighted for three seconds;
- a message from another person stays out of the opened history and shows the dot, and Esc returns to the newest messages and clears it;
- scrolling down loads newer pages up to the end, and sending works from there;
- a reopened search keeps its query and results, and Tab changes where it searches.

In English at 50 × 18, the texts fit, "Show more results" added the second page, and sending from an opened result returned to the newest messages.

On Windows, at `96db769`, the build, formatting, and clippy passed, and so did the 61 tests. In Windows Terminal at 80 × 24, searching, opening a result, loading newer pages, returning with Esc, changing the scope, and typing Polish letters worked. Input was sent by a program, so AltGr and the shortcuts of Windows Terminal were not tested. The mouse wheel was not tested either.

The dot appears only while newer messages are not loaded. When a result is already in the loaded history, a new message enters that history as usual and shows no dot.

Not verified: Linux, screen readers, and the notice about a missing message on screen.

## Update, backup, and logs

Checked on 2026-12-28 on macOS arm64 with OrbStack, PostgreSQL 19.0, and the `--smoke` profile. A disposable installation was built from `a2913a8`, the release before search, at schema version 6. It held 30 messages and one file.

- `operations.ts update` moved it to `1293df2` and schema version 7. The old messages and the file name were found, also with different letter case. A word that occurs nowhere gave no results.
- A coordinated backup passed `verify` and was restored into a separate project with empty volumes. The same searches worked there. Both indexes existed, and `yapper_app`, which is not a superuser, owned the extension.
- A unique phrase was searched for normally, with the table locked for more than a second, with the lock held past the 5-second limit, and in a query that is too long. The server logged the slow statement twice, the failed request, and the rejected request. The phrase did not occur in the logs of any service.

Not verified: a large installation, a deployment host, and an external S3 service.

## Full check

`pnpm check:full` passed on 2026-12-28 on macOS arm64 at `96db769`. It covers `pnpm check`, the static analysis of Go, the Go tests with PostgreSQL, LiveKit, and RustFS, the AUTH integration, and the container stack with the API contract. Its first run failed because the container check did not call the search operation. The check now searches for a message with different letter case and confirms that a request without access is refused.

## Review on 2026-12-29

A review of the commits after `e509cdc` led to further changes. They were checked on macOS arm64.

**Server.** `search_text` now folds case with the `pg_c_utf8` collation. Over all Unicode characters, the previous version differed from the folding in Go for 124 of them, and the new one for none. File names also use the bounded probe of 2,000 messages. On a separate database with 200,000 messages and 20,000 files, a file-name read took these times (best of five, both scopes within 5 ms of each other):

| File names that match | Complete query | Probe |
| --------------------- | -------------: | ----: |
| 99%                   |          44 ms | 20 ms |
| 1%                    |          21 ms | 19 ms |
| 0.05%                 |          19 ms | 18 ms |
| none                  |          18 ms | 19 ms |

When the probe finds fewer than 26 files, both reads run. A common name is therefore about 24 ms faster, and a rare one about 18 ms slower. All searches together use at most half of the database connections, and a search takes its place only after its request has been read.

**Web.** Reaching the newest page from an opened result jumped to the end and skipped the messages that had just loaded. The browser test now checks that the last message read stays on screen. It also checks that Ctrl+K in an open search does not reach the browser.

**Mobile and macOS.** A loss of access during a search left it loading after the return. The search now ends with an error and can be tried again. A shared mobile test covers this. The macOS change was built but not run.

**GPUI.** The client compiles again. An opened result becomes the live history when its last read has no changes, so the new-message dot does not stay. Enter on a button of the panel presses that button. These two changes have no test of their own.

**Checks.** `pnpm check:full` (which now also runs gofmt), `pnpm lint`, and `pnpm format:check` passed. `pnpm test:e2e` passed all 45 cases in Chromium, Firefox, and WebKit. The shared mobile tests passed on Android and on the iOS simulator, and the Android, iOS, and macOS applications built. The GPUI harness passed clippy and 72 tests, with one ignored. Not verified: the GPUI changes on Linux, and the changes to the mobile and macOS clients on a screen. Windows is covered below.

**Windows.** The GPUI client was checked on 2026-12-29 at `9860780`, against a disposable server and with input sent by a program. The build, formatting, and clippy passed, with 72 tests passed and one ignored. These cases worked on screen: clearing the dot and the unread mark at the newest end, no read reports before it (compared with `channel_reads` in the database), Enter on the selected result and on the buttons of the panel, Ctrl+K and Esc, retrying a failed search and a failed next page, and dates with the year. The check found two defects:

- After an opened window reached the newest end and the list was scrolled to its bottom, the next message was reported as read but stayed below the visible area. The window now follows new messages from its end, as the ordinary history does. A test that draws the list failed without this change and passed with it. It ran only in a temporary copy on macOS, because GPUI's test support would add 35 packages to the lock file.
- Tab left the search panel after its last button. The component library handles Tab before the panel sees the key, so the panel now uses the focus trap of that library.

Both fixes were checked on Windows on 2026-12-29 at `f5d0c7a`, in Polish. The build, formatting, and clippy passed, with 72 tests passed and one ignored. An opened result followed short and long messages from its end, stayed in place when scrolled up, and did not move when newer pages loaded. The same worked for a target in the loaded history. Tab and Shift+Tab went through all controls of the panel without leaving it. Physical keyboards, AltGr, and touchpads were not tested.

## Search fixes on 2026-12-30

Changing the text or scope clears results and pagination and cancels outstanding work on Web, GPUI and Terminal. Closing and reopening an unchanged search still preserves its results. The Rust clients index the names of readable text channels so filtering results no longer scans the catalog for each row. When every visible hit disappears with its channel, a nonzero cursor still offers the next page, including on macOS.

The shared mobile client and the Mac client retain new-message events received during the initial history read. They also check for the chosen message before trimming a history to 500 rows. Choosing a loaded message in the current history keeps page reads and the current scroll target's neighbours intact.

### PostgreSQL measurements

An isolated schema in a disposable PostgreSQL 19.0 Alpine container on macOS arm64 held 200,000 live messages in one channel, with one author and a file every tenth message. Each body contained a common word and 150 characters of filler. Each file name contained the same common word and a file-only word. Every 10,000th message and its file also contained a rare word. The fixture ran ANALYZE on both tables. Go 1.27.5 ran one store request at a time in the order below, with one warmup and seven measured reads per term. All reads completed. These are local medians, not concurrent-load or production latency estimates.

| Term                   |  Original | Per-query planning alone |   Final |
| ---------------------- | --------: | -----------------------: | ------: |
| Common in both sources |   30.1 ms |                  32.2 ms |  1.5 ms |
| Common in files only   |   51.9 ms |                  54.8 ms | 24.7 ms |
| Rare in both sources   | 2099.8 ms |                  83.4 ms | 54.6 ms |
| Absent                 | 2098.5 ms |                  81.8 ms | 53.7 ms |

Three of the original seven file-only reads took over two seconds. With pgx extended execution without cached statements for these searches, all seven took under 56 ms. Context7 returned the pgx master source, so the execution mode was also checked in the pinned v5.13.0 source.

The final implementation limits the file query to the visible text range when 26 text matches already guarantee another page. Otherwise it checks the first matching attachment per message in the newest 512 messages before falling back to the full file query. Reducing the probe from 2,000 to 512 alone with an ordinary join still took 55.3 ms for the file-only case. The lateral lookup keeps that probe local to the selected messages. Excerpts are generated only for the final 25 or fewer rows after the transaction ends. The newest history read fetches one extra row to establish its older cursor without a separate existence query.

### Verification

- `pnpm check:full` passed, including Go analysis, 184 passing Go tests under the race detector, the two documented skips, AUTH integration, container restart and API contract checks. The focused PostgreSQL race tests also passed. The file probe and the inclusive 25th text hit are compared with the full query, including multiple matching names on one message.
- `pnpm check` passed again after the last Web change, including lint with the shadcn rules, formatting, types, 76 Web tests and builds.
- All 65 shared tests passed on each of the Android host and iOS simulator targets, including delayed new-message indication and selection in a 501-message history. Android debug assembly and lint passed. Xcode built YapperMac and the arm64 iOS simulator target.
- Terminal passed 62 tests and Clippy with warnings denied.
- The Chromium E2E scenario for searching in another channel, extending history and replying passed against a fresh loopback stack. Firefox and WebKit were not rerun.
- A temporary macOS harness linked the GPUI source modules and enabled their platform dependencies without changing the shipped platform guards. It passed Clippy with warnings denied and 72 tests with one voice integration test ignored. Both Rust clients passed formatting checks.
- No native UI interactions, Windows or Linux builds, physical devices, or production workload were verified in this pass.
