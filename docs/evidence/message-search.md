# Message search evidence

## Server

Measured on 2026-12-28 on macOS/arm64, with the pinned `postgres:19.0-alpine`
(aarch64 Linux musl, GCC 15.2.0), through the non-superuser application connection.
The parent task verified public-schema `pg_trgm` installation, Polish/Cyrillic
trigrams, and an indexed `LIKE '%kanal%'` before implementation.

The measurement used a new per-test schema and dropped it afterwards. It did not
migrate or change the shared application's schema or messages. A schema at version
0006 held 200,000 live messages split alternately between two channels (100,000
each), one author, and 20,000 attached file names. Bodies contained `frequentword`
in every message, `rareword` every 10,000th message, `olderword` only in the older
100,000 messages, and `fivepercentword` every 20th message. `absentword` occurred
nowhere. Attached names contained `frequentword` and every 1,000th name also
contained `rareword`. The per-channel sample contained all 20 rare matches and
all 20,000 attachments because those sequences were even. `ANALYZE` ran after
migration. These are individual local measurements, with warm caches after data
creation; they are not cold-storage or concurrent-load percentiles.

Migration 0007 took **720.278 ms** on the populated schema. GIN index sizes were
**10,559,488 bytes** (`messages_search`) and **1,130,496 bytes**
(`attachments_search`).

Elapsed store reads include the transaction, both sources, merging, and excerpts:

| Probe rows | Scope   |     Rare |  Frequent |   Absent | Older half only |  About 5% |
| ---------- | ------- | -------: | --------: | -------: | --------------: | --------: |
| 256        | channel | 6.683 ms | 72.527 ms | 2.558 ms |      303.453 ms |  2.709 ms |
| 256        | all     | 5.288 ms | 73.032 ms | 2.452 ms |      320.900 ms | 48.300 ms |
| 2000       | channel | 9.336 ms | 71.120 ms | 7.344 ms |      323.528 ms |  2.646 ms |
| 2000       | all     | 9.126 ms | 72.586 ms | 7.326 ms |      333.080 ms |  3.081 ms |

The selected 2,000-row probe avoids the complete text GIN scan for both frequent
and 5% matches. Compared with 256 rows, it adds roughly 4–5 ms for rare or absent
words but reduces the all-channel 5% case from 48.300 to 3.081 ms. The adverse
older-half distribution still uses the complete query: 323.528 ms per channel
and 333.080 ms globally. Later pages at `before=100000` with the selected probe
and the frequent word took 65.383 ms (channel) and 67.500 ms (all).

Before the bounded probe, the original separate GIN reads on 200,000 messages
and 20,000 files took **545.890 ms** per channel and **586.741 ms** globally for
the frequent word, exceeding the 500 ms gate. Raising expression-index statistics
to 1,000 did not fix that (583.730 and 582.409 ms). That statistics alteration was
experimental and is not in the migration. The bounded probe is an approved plan
change; matching, cursors, and the 26 unique candidates per source are unchanged.
A regression compares complete and probed pages for matches inside, outside, and
across the probe boundary, including duplicate file matches and later cursors.

`EXPLAIN (ANALYZE, BUFFERS)` measured these plans for the selected probe. Times
below are statement execution times, separate from the elapsed reads above:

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

The ordered probe's measured shape was `Limit → Subquery Scan (folded LIKE
filter) → Limit 2000 → Index Scan Backward using messages_pkey`, with live-body
and channel predicates inside the bounded read. There was no sort inside the
probe. Later-page plans kept `sequence < 100000` as an `Index Cond`.
The complete text plans used `Bitmap Index Scan on messages_search → Bitmap
Heap Scan → participant/channel joins → top-N Sort → Limit 26`. File plans used
`Bitmap Index Scan on attachments_search → Bitmap Heap Scan → messages_id_key
lookup → participant/channel joins → Sort → Unique → Limit 26`, so multiple
matching names cannot consume the candidate limit. Frequent file queries sorted
20,000 matches (external merge); rare file queries sorted 20. Empty searches
visited the GIN indexes without message lookups. Each word has its own escaped
`LIKE` predicate joined with `AND`; query values never enter SQL source text.

Task 1 verification: the initial test-first run failed because search types and
methods did not exist. Sandbox restrictions also blocked local listeners in that
initial run; service-dependent checks were rerun with the required local access.
`pnpm generate:api`, `pnpm check:api`, `pnpm test:server` (race-enabled), and
`pnpm check` and `./scripts/check-go-analysis.sh` passed. The repository build reports its existing large Web chunk
warning. Search integration tests cover Polish/NFC folding, literal wildcards,
file deduplication and mixed-source pagination, removal/expiry/deleted channels,
validation before database access, excerpts/graphemes, HTTP 401/400/429, and
per-participant rate limits. Backup/restore, deployed ingress/database log
inspection, full container acceptance, and client search/window behavior remain
for later tasks; they are not claimed here.

Task 1 is committed as `701a4af`. Task 2 adds the bidirectional timeline contract;
its first test run failed on the missing `HistoryCursor` and `After` field.
`TestHistoryAround` and `TestHistoryAfter` then passed on 120 messages, covering
middle/edge/deleted targets, both cursor values, chronological order, continuous
forward pagination, and deleted channels. HTTP tests reject multiple cursors,
including multiple zero values, duplicated values, negatives, and malformed
values. Store validation rejects invalid cursors before database access. Reads,
revision and cursor-existence checks share the repeatable-read transaction;
`after` and both `around` halves use direct sequence bounds. All Go callers and
the generated API types were updated. The repository type-checks without any
client implementation or fixture changes.

Task 2 checks passed: `pnpm generate:api`, `pnpm check:api`, `pnpm test:server`
(with `-race`), `pnpm check`, and `./scripts/check-go-analysis.sh`. No client feature
code was changed; no deployment or shared development migration was executed.
Tasks 3–8 remain open.

Documentation lookup: Context7 covered uniseg 0.4.7. Its x/text result did not
confirm coverage of pinned 0.45.0; the `Form.String` normalization API was also
checked in the locally installed 0.45.0 source. The requested
`superpowers:executing-plans` skill was unavailable, so the recorded test-first
steps were executed directly without subagents.
