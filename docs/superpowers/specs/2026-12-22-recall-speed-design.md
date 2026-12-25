# Faster and steadier memory recall

Status: approved by the owner on 2026-12-22.
Base branch: `release/3.x`. Milestone: `v3.16.0`.
Issues: #4412, #4195, #4593, #4038, #4447.

## Intent

The recall hooks lose memories, because a recall takes too long.
The agent then works without context that ICM (the memory server) holds.
The owner wants the turn-start recall to fit its time budget, and wants a session to start with the last good memories when the server fails.

## What we measured

All numbers are from 2026-12-22, from one Mac to icm 0.11.10 in the home cluster.

- The time of a recall follows the length of the query: 95 ms for 100 characters, 328 ms for 500, 1226 ms for 2000.
- The server does not run parallel recalls at the same time. Four parallel recalls take about as long as four in a row.
- One prompt sends up to 7 recalls with the same query text: up to 3 main recalls, then up to 4 fanouts.
- A burst of 4 sessions with 600-character queries made the server answer 503 for less than a minute.
- On 10 real prompts, a blind rating found 25 relevant records in 8 of them. The table shows how many of those each query found.

| Query | Relevant records found | Median time of one recall |
|---|---|---|
| Today: 600 characters | 12 of 25 | 408 ms |
| Today's parts, cut to 200 characters | 17 of 25 | 211 ms |
| Prompt only, cut to 200 characters | 17 of 25 | 207 ms |
| Fixed shares: prompt 120, activity 40, last reply 40 | 14 of 25 | 220 ms |
| Separate parts in the `queries` argument | 10 of 25 | 415 ms |

The sample is small.
It shows that the short query is not worse. It does not prove that it is better.

## Goals

1. The turn-start and subagent recalls use a query of 200 characters at most.
2. A session start serves the last good memories when the server gives none.
3. The user can set the two time budgets.
4. A benchmark gives a pass or a fail for the milestone.

## Non-goals

- A change to ICM. The spike #4605 covers that.
- A cache for the per-prompt recall. Its result fits one prompt only, and the session ledger already drops records that the agent has.
- The project filter that also matches `my-llmenv`. Issue #4606 covers that.
- The stateless recall (`adaptive_recall: false`). It has no time budget today, and it gets none here.

## Anti-goals

- Old memories that look current. Each cached answer states its age.
- A benchmark that takes the live memory server down.

## Approaches

| Approach | Tradeoff | Decision |
|---|---|---|
| A. Shorter query in llmenv | Small change. Each recall takes about half the time. | The owner picked this. |
| B. Faster recall inside ICM | Possibly the largest gain. Needs upstream work, and the cause is not confirmed. | Spike #4605. |
| C. One large recall in place of 7 | One round trip. It mixes the records of other projects again, which #2950 fixed. | Rejected. |
| D. One batched request (#4592) | ICM rejects a JSON-RPC batch with a parse error, and the session-start calls are not the slow ones. | Rejected. #4592 closes. |

## Part 1: shorter query (#4412, #4195)

File: `src/hook_run/relevance.rs`.

- Add `RECALL_QUERY_CAP = 200`. `turn_query` and `subagent_query` use it.
- Rename `QUERY_CAP` (600) to `ERROR_QUERY_CAP`. Only `error_query` uses it, because the short length was not tested for errors.
- `join_capped` takes the cap as a parameter.
- Remove `PROMPT_CAP`. The order of the parts stays: prompt, activity terms, fresh error, last reply. The join cuts at the cap, so a long prompt uses all of it.
- A long prompt can push out the fresh error. This is accepted. The failure hook usually sent the memories for that error already. It does not when `failure_recall` is off or the error is generic, and a long prompt then drops the error from recall.
- `TAIL_CAP` stays at 300. The join cuts it.

The skip notice in `waves.rs` already prints the elapsed time, which #4412 asks for.

Tests, in the same file:

- `caps_never_split_a_char` checks `RECALL_QUERY_CAP`.
- New: a 300-character prompt gives exactly its first 200 characters.
- New: a short prompt keeps the activity terms, the fresh error, and the start of the last reply.
- New: a 700-character task gives a subagent query of 200 characters.
- New: `error_query` still keeps up to 600 characters.

## Part 2: budget keys (#4038)

Two optional keys on a `features.memory` entry:

| Key | Type | Range | Default | Used by |
|---|---|---|---|---|
| `session_start_budget_secs` | integer | 1 to 20 | 5 | session start |
| `turn_start_budget_secs` | integer | 1 to 20 | 3 | prompt, subagent start |

The upper limit stays below the 30 s that Claude Code gives a prompt hook.

Rules:

1. The fields are `Option<u32>` on `Memory` in `crates/llmenv-config/src/schema.rs`, with one shared range constant beside `WAKEUP_MAX_TOKENS_RANGE`.
2. The range is checked in the two places that check `wakeup_max_tokens` today: `validate_memory` in `validate/servers.rs`, and `src/merge/bundle_file.rs`. The error names the key, the value, and the range.
3. `MemoryHookSettings` in `src/mcp/resolve.rs` carries both values, and `AdaptiveCtx` hands them to the flows.
4. `Deadline::session_start`, `turn_start`, and `subagent_start` take the budget as a parameter. The default constants stay in `recall_deadline.rs`.
5. Each recall call also has its own timeout, `HOOK_TIMEOUT` (2 s). A larger budget alone would not help a slow server. When a key is set, the timeout of each recall call in that flow is the larger of 2 s and half the budget. When the key is unset, the timeout stays at 2 s.
6. `WAVE2_CUTOFF` becomes half of the turn budget. The default stays at 1.5 s.
7. The budget notice prints the configured number.

Tests: each range edge (0, 1, 20, 21) in both validators, the defaults, a cut at a configured 1 s budget, and the cutoff at half the budget.

## Part 3: last good session start (#4593)

New module: `src/hook_run/adaptive/last_good.rs`.

### What is saved

One JSON file per server, project, and scope set, in the state directory.
The name is `recall-last-good-<hash>.json`.
The hash is `record_hash::hash_prefix` over the server URL, the project, and the list of scope queries, with a newline between them.
The file name never holds the URL itself.

The file has a version number and three parts. Each part has its own save time in Unix seconds:

| Part | Content | Saved when |
|---|---|---|
| `wake` | wake-up text, before the project memories are joined | `icm_wake_up` answered |
| `project` | project memories text | `project_memories` returned `Some(true)` |
| `scope` | a map from each scope query to its records (id, topic, text) and its own save time | that query answered |

An answer replaces its own part only. An empty answer is an answer, and it replaces the part.
A scope query that did not run, because the output budget was full, keeps its saved records.
A record that ICM cut short is never saved. The wake-up text and the project memories pass through `drop_cut_items` today. Scope records do not, so the save step drops each scope record that ends with `CUT_MARKER`. The live output of scope records does not change.
A part that was served from the file is never saved again, so its age stays true.

### When it is served

At `session_start` only, for each part on its own:

- `wake`: the call returned an error, which includes a budget cut.
- `project`: the call did not return `Some(true)`, which includes a cut and an open breaker.
- `scope`: for each query that failed, was cut, was skipped by the open breaker, or did not run after one of these. A query that did not run because the output budget was full is not served.

A resumed or forked session makes no wake-up call, so only `scope` applies to it.
Live scope records go out first. Saved records then fill the output budget, and a record goes out one time only.
Served records are not marked as sent in the ledger. The ledger knows a record by its id only, so a mark would hide a newer text of the same record. A record can therefore go out two times: one time as a saved copy and one time live.

`Outcome` gets a `skipped` flag for a call that the open breaker skipped, and `complete()` is false when it is set.
Today a skipped scope set counts as complete, so the next prompt does not try again.
`turn_start` also changes: when the breaker skipped the scope fallback, the scope set stays pending, and a later prompt tries again. Such a try costs no network call while the breaker is open. A failed or cut fallback is still tried one time only, as today.

### Age limit

New key `recall_cache_max_age_hours` on `features.memory`: integer, 0 to 168, default 24.
The owner chose 24 hours, because the first session of the morning is the case that fails.
The value 0 turns the file off: llmenv neither reads nor writes it, and it deletes the file of the current key.
A part older than the limit is not served. A part with a save time in the future is not served.
The key is validated in the same two places as the budget keys.

### Notice

One notice covers all served parts. It uses the age of the oldest one, in minutes below 2 hours and in hours from there:

```text
llmenv: a memory recall at session start failed, so llmenv used a saved copy of the session-start memories that is 14 hours old. A newer memory can be missing. Fix: run `llmenv doctor` to check the memory server.
```

When the saved copy replaces the wake-up pack, the "memory wake-up skipped" notice does not go out.
The other failure notices stay, because each one names a call that did fail. The saved-copy notice goes out after them.
When nothing can be served, the notices of today stay as they are.

### File safety

- Write with `write_owner_only_atomic`, because the file holds memory text.
- Read with `read_file_bounded` and a limit of 256 KiB. A larger, corrupt, or wrong-version file counts as no file, and the log names it.
- A failed write or read never fails the hook. It goes to the log.
- After a save, delete each `recall-last-good-*.json` with a change time older than the upper limit of the age key. Do not follow links.
- Two sessions can save at the same time. The last one wins, and the atomic write keeps the file whole.

### Tests

Use the mock server of the present adaptive tests, and an injected clock.

- A good start saves all three parts. A failed start then serves them, with the notice.
- Each part is served alone when only its call fails.
- An open breaker serves the project and scope parts.
- A part at the limit is served, and a part 1 second older is not. A future time is not served.
- A different project, URL, or tag set gets a different file.
- The value 0 writes no file and serves nothing.
- A corrupt file and a file over 256 KiB give the behavior of today.
- The file mode is `0600`.
- A served record is not marked as sent, and a newer text of the same record goes out on the next prompt.
- A scope fallback that the open breaker skipped runs again on the first prompt after the breaker closes.
- A session start with no room for scope recalls keeps the saved scope records.
- A scope record that ends with `CUT_MARKER` is not saved.

## Part 4: benchmark and gate (#4447)

New files: `scripts/bench-recall.py` and `scripts/bench-recall.schema.json`.
The script is a PEP 723 file (it names its own dependencies) that `uv run` starts, with a pinned `jsonschema`.

- Arguments: `--url`, `--clients` (default `1,4,8`), `--rounds` (default 5), `--query-chars` (default 200), `--db-bytes` (the size of the database file, which the script cannot see), `--isolated-copy`, `--allow-writes`, and `--project` (default `llmenv`).
- It refuses a host that is not loopback, and `--allow-writes`, unless `--isolated-copy` is given. The help text says that the server MUST hold a copy of the database, and that a burst made the live server fail.
- One client round makes a wake-up, then the turn-start pattern: one project recall beside the global topics in a row, then 4 fanouts in parallel. `--allow-writes` adds one store and one transcript record.
- Each round uses a new query from a list in the script, because a repeated query can be faster.
- An HTTP error, an MCP error, and a timeout each count as a failure, and never as a fast answer.
- It prints JSON for each client count and call kind: `p50_ms`, `p95_ms`, `max_ms`, `failures`, and `over_budget`. The kind `turn_main` is the time of the whole main wave, and `turn_all` includes the fanouts.
- It validates the output against the schema before it prints, and exits non-zero when the output is not valid.

The gate: with 4 clients, the p95 of `turn_main` is below 1500 ms, with 0 failures.
The run uses a second ICM server with a copy of the live database and the same CPU and memory limits as the live one.
The owner makes that server, because it needs cluster access.

The baselines go to `docs/reference/recall-benchmark.md`: one run with 600-character queries (`--query-chars 600`) and one with 200.
There is no CI job, because a real database is private and a synthetic one does not show the real cost.

No valid number exists yet for the 200-character query with 4 clients.
The estimate is about 2.5 s: 4 clients, 3 main recalls each, 210 ms for each recall, one after another.
Parts 1 to 3 ship in any case.

## Documentation

- `website/docs/mcp.md`, section "Adaptive recall": the query length, the budget keys in place of "The budgets are fixed", and the saved copy.
- `website/docs/configuration.md`: the three keys in the `features.memory` table, each with "(added in v3.16.0)".
- `CHANGELOG-3.md`: one entry for each of parts 1, 2, and 3. Then run `scripts/sync-changelog-doc.sh`.

## Order of work

Each part is its own pull request or direct set of commits, in this order: 1, 2, 3, 4.
Part 3 uses the config path that part 2 builds.

## Left to the builder

- The names of private functions and types.
- How the injected clock reaches `last_good.rs`.
- The list of benchmark queries, with no private text in it.
- How the per-call timeout reaches the client in part 2.

## Calls that the writer made

The owner can change each of these:

- The error recall keeps 600 characters.
- The key names, the 20 s upper limit, and the per-call timeout rule in part 2.
- The hourly key with 0 as "off", and the 7-day upper limit.
- A saved copy for the session start only.
- No CI job for the benchmark, which differs from the text of #4447.
