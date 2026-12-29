# Load and recovery checks

Run `tests/load/run.sh` from the checkout with Node, dependencies from `npm ci`, Docker Compose and Linux containers using cgroup v2. Each run builds the headless debug server with the locked Rust dependencies. The build can use the network and a read-only copy of existing crates.io package caches. Runtime tests use only a private Docker network. Every server has a 2 CPU and 256 MiB limit. Each invocation creates a separate Compose project and removes its networks, containers and volumes on exit. No host port is published.

The test enables anonymous access **inside this disposable environment only**. It uses `POST /api/v1/operations` and `GET /api/v1/events`. Server addresses are fixed Docker service names. The suite checks routing at the HTTP endpoint level. Desktop selection, TLS, user authorization and proxy routing have separate coverage.

## Reproduction and pass criteria

1. Create a project and 300 tickets with one research finding each. Use a second server with the same project prefix, first ticket ID and retry keys but different data.
2. Start two independent writer containers. In 12 synchronized rounds, both try to replace a title from the same revision. Require one success and one HTTP 409 reporting the new revision each round. Race an identical note request from both clients and require identical receipts. Then each client appends 500 unique notes to one ticket, with one outstanding request per client.
3. Require contiguous revisions, exact note contents with no duplicates and the winning title. Follow every history cursor and verify strictly descending sequence numbers. Exercise full-text search over notes, DQL with a note predicate and ordering, and counts by priority with a one-row search limit. Check all expected IDs in order and both counts on every sample.
4. Subscribe to change events, hold an independent SQLite writer lock, submit a write and kill only the primary test server. Require loss of the HTTP request and event stream. A new write must fail while the endpoint is down. The second workspace must remain available and unchanged. Recreate the primary, require an initial resync, retry the interrupted operation and verify its change event. Replay the write and a create request and verify the original receipts.
5. Run the [operator backup and verification commands](backup.md). Kill the first restore when its temporary database has a nonempty WAL. The final database path must be absent. Retry the same restore destination and compare the next backup byte for byte. Start the recovered server, replay receipts and check all 300 tickets, 1,302 notes and queries again. The operator's `Killed` message during the interrupted restore is expected.

Every correctness check is mandatory. Each Node phase has a two-minute deadline. Requests time out after 10 seconds and event streams after 20 seconds. CPU, peak resident memory and database directory usage are sampled on the primary after both writers exit and all query samples complete, before fault injection. CPU is cumulative container CPU time, memory is PID 1's Linux `VmHWM` and disk is allocated KiB including SQLite sidecars.

## Baseline

Each query runs three warmups followed by 40 timed samples after the writers finish. Append samples include concurrent writers. Latencies measure Node's elapsed time from request construction through response decoding. Nearest-rank p95 must be at most 100 ms for every row, including each writer's first and last 50 requests. This is a bounded development regression check. Production performance depends on storage, concurrency, authentication and network conditions.

The gate checks every timing window against the original 100 ms threshold. It reports violations after the recovery checks so that a latency regression still produces durability results.

The following run used Linux aarch64 containers with Rust 1.100.1 and Node 22. Both worker windows and all aggregate p95 values passed.

| Operation        | Samples |      p50 |      p95 |  Maximum |
| ---------------- | ------: | -------: | -------: | -------: |
| Left writer      |     500 | 26.69 ms | 48.64 ms | 53.38 ms |
| Left, first 50   |      50 |  5.26 ms |  8.70 ms |  9.04 ms |
| Left, last 50    |      50 | 44.83 ms | 51.63 ms | 52.97 ms |
| Right writer     |     500 | 26.68 ms | 47.99 ms | 56.77 ms |
| Right, first 50  |      50 |  6.00 ms |  8.74 ms | 10.98 ms |
| Right, last 50   |      50 | 45.09 ms | 51.63 ms | 55.02 ms |
| Text search      |      40 |  4.31 ms |  5.58 ms |  6.47 ms |
| DQL              |      40 |  5.11 ms |  5.96 ms |  9.24 ms |
| Dashboard counts |      40 |  1.99 ms |  2.89 ms |  3.16 ms |

| Primary server resource |    Observed |  Pass limit |
| ----------------------- | ----------: | ----------: |
| Peak RSS                |  20,836 KiB | 131,072 KiB |
| CPU time                | 13.994135 s |        60 s |
| Allocated data          |   9,572 KiB |  65,536 KiB |

## Deep history investigation

The initial pilot recorded append p95 of 48.32 and 48.19 ms across 500 calls per writer. A second run added separate early and late samples. It **failed** the 100 ms limit for the final 50 calls from both writers. That version stopped at the first failed assertion in each writer, before printing overall timing.

| Writer | First 50 p50 | First 50 p95 | Last 50 p50 |   Last 50 p95 |
| ------ | -----------: | -----------: | ----------: | ------------: |
| Left   |      9.57 ms |     13.30 ms |    88.31 ms | **102.86 ms** |
| Right  |      9.31 ms |     15.27 ms |    86.83 ms | **102.83 ms** |

Before schema 15, the pattern was consistent with a cost that grows with the existing history. SQLite's [note insert trigger](../crates/sqlite/src/scoped_index.sql) appends each searchable note to the ticket's combined text. The [document update trigger](../crates/sqlite/src/fragments.sql) then removes and replaces complete word and trigram entries. Both writers also share a serialized SQLite connection. This code path revisits prior text on each append. Wall times include competing workloads on the host, so these measurements do not isolate the cost of any one trigger.

Keep the first and last windows in future comparisons. If the late window regresses while the first stays stable, profile the aggregate text update and FTS index maintenance before changing the budget. An incremental indexing change must preserve search ordering, snippets, note-level predicates and exclusion of link history that could disclose a restricted ticket.


## Incremental indexing

Schema 15 moves note matching to the existing per-note word and trigram indexes. Inserts update counters and index only the new searchable note. Edits to title, body and labels index the ticket fields. Generated link notes remain excluded. SQLite identifies candidates within the caller's project scope and any explicit project filter. The reader reconstructs their logical text in chronological order so phrases can span notes. Ranking and excerpts use SQLite's own tokenization with per-ticket BM25 statistics. The reader performs no deferred database writes.

The eligibility filters run before assembling note histories. Each candidate can have up to two million searchable note characters including separators. Searches also have a five-second limit, a shared work budget and a one-million-position limit per ranked field. Over-budget queries return an error. Search a smaller project, narrow the text, use note-level predicates or open the ticket directly by ID. See the [parity tests](../crates/sqlite/src/search/parity.rs) for comparisons with the original combined FTS index.

The Docker gate adds a third client, coordinated with both writers at ten checkpoints. It searches for a term repeated throughout the deep ticket and runs a dashboard count at each checkpoint. After both writers exit, it times the first search against the complete history before doing any verification reads. The original append, timing, memory, durability and recovery gates remain in force.

### Schema 15 results

Linux ARM64 Docker run at `9f2b43f` with the two writers and third reader passed every 100 ms p95 gate. Exact history, visibility, retries, restart, backup and interrupted restore checks passed. A single first read gives one elapsed time, not a percentile.

| Operation | Samples | p50 | p95 |
| --- | ---: | ---: | ---: |
| Left writer | 500 | 4.12 ms | 8.10 ms |
| Right writer | 500 | 4.22 ms | 8.19 ms |
| Left, first 50 | 50 | 4.24 ms | 7.62 ms |
| Right, first 50 | 50 | 4.42 ms | 7.62 ms |
| Left, last 50 | 50 | 6.15 ms | 16.92 ms |
| Right, last 50 | 50 | 6.05 ms | 15.58 ms |
| Deep search during writes | 10 | 12.29 ms | 24.89 ms |
| Dashboard during writes | 10 | 6.29 ms | 8.84 ms |
| First deep search after writes | 1 | 29.04 ms | — |
| Text search | 40 | 9.11 ms | 10.44 ms |
| DQL | 40 | 8.55 ms | 9.65 ms |
| Dashboard counts | 40 | 4.08 ms | 13.84 ms |

Late append p95 fell from 51.63 ms to at most 16.92 ms. Standalone reads were slower than the baseline, especially counts, which rose from 2.89 ms to 13.84 ms at p95. Keep tracking both costs as the number of candidates grows. The primary used 25,636 KiB peak RSS, 4.48 seconds of CPU and 7,176 KiB of allocated data. Host contention and the additional reader differ between runs.
