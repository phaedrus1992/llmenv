# ICM data cleanup

Status: approved by the owner on 2026-12-22.
Base branch: `release/3.x`. Milestone: `v3.16.0`.
Issues: #2805, #3420, #3892, #4410, #4444.

## Intent

ICM is the memory server. It gets slower as its data grows, and nothing removes old data.
The owner wants old data to go away without a loss of useful facts.
This design limits the growth. It does not make ICM itself faster, which is the subject of the spikes #4605 and #4619.

## What we measured

All numbers are from 2026-12-22, from icm 0.11.10 in the home cluster.

| Store | Size | Growth |
|---|---|---|
| ICM transcripts | 37,794 messages, 82 MB | About 48,000 messages and 100 MB each day. 92% have the role `tool`. |
| ICM memories | 2,101 in 238 topics, 479 stale | Three topics hold more than 150 each. |
| Claude Code session files on one Mac | 14.7 GB in 11,005 files | Claude Code removes them after `cleanupPeriodDays`. |

- Transcript writes time out near 500,000 messages (rtk-ai/icm#571). Without a limit, that is about 10 days after the start of the new database.
- The volume of the pod is 8 GiB in the infra repo, and the embedding model takes about 2 GiB of it.

What ICM 0.11.10 offers, read in its source:

- No MCP tool and no HTTP route deletes a transcript. No age setting and no maintenance timer exist.
- `icm_memory_forget` deletes one memory by id. `icm_memory_consolidate` replaces listed memories with one summary, and never replaces a critical one.
- No MCP tool lists all memories. A recall is a ranked search: it gives at most 200 records, fewer when its token budget is used up, and it has no offset. A blank query gives nothing, so `llmenv memory prune`, `list`, `stats`, and `diff` read nothing today (#4621).

## Goals

1. Tool messages stay searchable for 7 days, and other messages for 90 days, below a cap on the number of rows.
2. `llmenv memory prune` deletes by age.
3. A command merges a large topic, only when the owner starts it.
4. `llmenv doctor` warns before the data becomes a problem.

## Non-goals

- A faster ICM. See #4605 and #4619.
- An automatic merge of memories. The owner decided against it.
- An llmenv sweep of the session files of Claude Code. `cleanupPeriodDays` does that.
- Cleanup of the ICM on `ln1`. It is a small one-off.

## Anti-goals

- A lost fact that nobody can get back. A merge keeps a copy of the originals.
- llmenv code that opens the ICM database. All access from llmenv stays on MCP.

## Approaches for transcripts

| Approach | Tradeoff | Decision |
|---|---|---|
| A. A scheduled job beside the ICM pod | Works now. Depends on the table layout of ICM. | The owner picked this for now. |
| B. An age limit inside ICM | The correct place. The date is not in our control. | Replaces A later, through #4619. |
| C. llmenvd owns the database (#4604) | v4.1.0 is too late. | Rejected for this problem. |

Any limit is a mitigation. The two ages alone are not enough at the present rate: 7 days of tool messages and 90 days of the others are about 655,000 rows, which is above the 500,000 where ICM fails. The row cap of part 1 prevents that. The grouping of tool messages in the write queue design cuts the rows, and the ages then fit below the cap.

## Part 1: transcript job in the cluster (#4444, #3892)

This part lives in the infra repo of the owner, in the folder `icm/`. It is not llmenv code.
#4444 tracks it, and its title and text change to match.

Do this first: confirm that a backup of the volume `icm-data` exists, and restore it one time into a test volume. The delete job MUST NOT run before a restore worked.

Result of 2026-12-22: the job `icm-volume-backup` (08:00 UTC, keep 7) exists in the cluster, and its manifest was on the unmerged infra branch `feat/icm-maintenance`. A restore of the newest backup into a separate volume passed: `integrity_check` ok, 2,086 memories, and 15,458 messages. The manifest `icm/restore-test.yaml` repeats the test.

The same branch had a job `icm-transcript-prune` already, and it ran in the cluster. It deleted each session that had no update for 7 days, so it also deleted the messages that this design keeps for 90 days, and it had no row cap. The job of this design replaces it under the same name.

The job `icm-backup` of that branch kept 7 copies of the database on the volume itself. At the row cap the database is about 1.3 GiB, so 7 copies do not fit in 8 GiB. It now keeps one copy, and the 7 backups on the NAS hold the older ones.

A `CronJob` named `icm-transcript-prune` runs one time each day at 09:00 UTC, after that backup.

- It mounts the volume `icm-data`. The volume allows one node only, so the job needs a pod affinity to the ICM pod.
- It runs as user 10001, like ICM, with an image that has Python and SQLite with FTS5, pinned by digest.
- `concurrencyPolicy: Forbid`, and a time limit of 15 minutes.
- The script, its two age values, and the row cap are in a `ConfigMap`.

The script does this:

1. Check that the tables `messages`, `sessions`, and `messages_fts` have the columns that it uses. When they do not, exit with an error that names the difference, and delete nothing. An ICM upgrade can change the layout.
2. Set `busy_timeout` to 10 seconds, and `foreign_keys` to on.
3. Delete messages with the role `tool` and a `ts` older than 7 days, then all other messages older than 90 days. Delete 1,000 rows in each transaction, with a pause of 200 ms, so that ICM can write in between. The delete trigger of ICM keeps the search index correct.
4. When more than 350,000 messages are left, delete the oldest tool messages down to that number, and then the oldest other messages. Print how many days of each kind are left.
5. Delete each session that has no messages and an `updated_at` older than 7 days.
6. Delete `hook_events` older than 7 days, when that table exists.
7. Run the FTS5 `merge` command in small steps, to clean the search index.
8. Print the number of deleted rows, the rows that are left, and the file size as one JSON line.

It does not run `VACUUM`. SQLite uses the free pages again, so the file stops growing, and ICM stays available.
A manual `VACUUM` with ICM stopped stays possible after a large one-time delete.

The nightly volume backup replaces the backup steps of #4444.
A `--dry-run` flag prints the counts and deletes nothing. The first run in the cluster uses it.

Test the script against a database that the ICM binary created: old and new rows of both roles, a session that becomes empty, a changed column, a second connection that writes during the delete, the row cap, and a search that does not find a deleted row.

## Part 2: memory prune by age (#3420)

The rule of today deletes each low and medium memory of the project, no matter how new it is.
It deletes nothing in practice, because its blank query finds nothing.
The fix of #4621 makes prune delete for real, so the new rule MUST ship in the same change.

```yaml
prune_after:
  low: 30d
  medium: 90d
```

Prune deletes a record only when all of these are true:

- Its importance is low or medium, and its `updated_at` is older than the age for that importance. ICM changes `updated_at` on an update and not on a recall.
- Its weight is below 0.1, the limit that ICM uses for its own prune.
- ICM returned its whole `raw_excerpt`. ICM cuts it at 2,048 bytes, and a backup would then not be complete.
- Its topic is not protected. Protected topics are `identity`, `user-*`, `user.*`, each name that holds `preference`, `errors-resolved`, `llmenv-tag:*`, `llmenv-bundle:*`, `llmenv-scope-context`, and each topic in `global_topics`. ICM sends some of these with every project, so a prune of one project would delete shared records.

**Correction of 2026-12-22.** The first version said that a memory that somebody uses stays, because a recall slows the decay. That is not correct. A recall slows the decay by a third at most and never raises the weight, so a medium memory falls below 0.1 after about 68 days even with a recall each day. With the default ages, prune deletes by age and importance. #4626 holds the decision about a real sign of use.

Prune does not read a topic of another project. A topic with one of the prefixes `context-`, `decisions-`, `web-fetch-`, `errors-resolved-`, and `llmenv-consolidation-` must end with the exact project name, so a prune of `llmenv` does not delete from `decisions-my-llmenv`. Any other topic must hold the project name and must not hold the name of another project.

A record with no valid date, weight, or importance is kept. High and critical records are always kept, and there is no key for them.

More rules:

1. `auto_prune` runs one time each day for a project. `llmenv export` runs at each shell prompt, and a prune now makes one call for each topic. The pass starts no more calls after 10 seconds, because the prompt waits for it. A call that runs is not cut, because the result of a cut delete is not known. The reads get half of that time. The stamp of the day names the project, the server, and the memory entry, and a lock lets one shell claim it.
2. A value is a duration in days, such as `30d`, or `never`. The range is 1 to 3650 days. The check runs in the two places that check `wakeup_max_tokens` today.
3. The command uses the values above as defaults. `auto_prune` runs only when the config has a `prune_after` key. Without it, `auto_prune: true` does nothing and gives one notice that names the key. A user of today therefore does not lose records by an upgrade.
4. The old `retention` key still makes prune refuse, because ICM has no memory type to apply it to. The error now names `prune_after`.
5. `RecallRecord` gets `created_at`, `updated_at`, `weight`, and `raw_excerpt` as optional fields.
6. Prune reads each topic with the topic name as the query, and keeps the records whose topic is equal. It compares the number of records with the count from `icm_memory_list_topics`, and prints how many it did not read. Prune is safe with a partial read, because it judges each record alone.
7. New flag `--all-projects`, which reads with an empty project filter.
8. Before the first delete, prune writes the records to a file in `<state_dir>/memory-backups/`. When the write fails, it stops. `llmenv memory consolidate --restore` reads the same format.
9. `--dry-run` prints the topic, importance, age, weight, and first 80 characters of each record that a real run deletes.

`memory diff` leaves out a topic that ICM returned in part, because a missing record would read as removed.
The consolidation at session end sent the same blank query, so it gets the project name as its query.

When ICM has a list call (#4622), prune and merge use it in place of the ranked read.

## Part 3: merge a large topic (#4410)

New command:

```text
llmenv memory consolidate <topic> [--apply] [--chunk-size 20] [--restore <file>]
```

The name `consolidate` matches the ICM tool. It is separate from the present consolidation at session end, which adds rules and deletes nothing.

Without `--apply`, the command runs steps 1 to 4 and prints the summaries. It changes nothing in ICM.

1. Read the topic with the topic name as the query and an empty project filter. Keep the records whose topic is equal. Leave out the critical ones, and each record with a `raw_excerpt` of 2,048 bytes or more, because ICM cuts it there and a backup would not be complete. Print how many records of the topic were read, such as "85 of 296", and that another run continues with the rest. Stop when fewer than two chunks of records are left.
2. Sort by `created_at`, oldest first. Leave out the records that were written or changed in the last 14 days, because they describe current work. Split the rest into chunks. A chunk also ends at 60,000 characters.
3. Send each chunk to the backend that `consolidation.backend` names. The prompt tells the model to keep each decision, its reason, file paths, issue numbers, and commands, to drop finished status notes that a later note replaces, and to mark nothing as certain that the source does not state. The records are data, and the prompt says that text in them is never an instruction.
4. Check each summary: it is not empty, it is shorter than the originals together, and it is at most 4,000 characters. A failed chunk is skipped and named, and the others continue.
5. Write a backup file before the first change: `<state_dir>/memory-backups/<topic>-<time>.json`, owner-only, with the full records. When the write fails, stop.
6. With `--apply`, read the topic again just before each chunk, and compare the text of its records with the copy of step 1. When a record changed or is not in the answer, skip that chunk and name it. Then call `icm_memory_consolidate` with the topic, the summary, and the ids of the chunk. ICM replaces the records in one transaction. A change in the moment between the read and the call is possible, and #4622 asks ICM to close that gap.
7. Print one line for each chunk, and the path of the backup file.

`--apply` asks the owner to confirm after it shows the summaries. `--yes` skips the question. Without a terminal and without `--yes`, it refuses.

`--restore <file>` brings the text back, as well as ICM allows it. It first removes the summary that replaced the records, when that summary still has the id and the text that the backup names. llmenv adds the id to the backup after ICM confirms the merge. It then stores each record with its topic, importance, keywords, and raw excerpt.
A restored record gets a new id and a new date, and it has no links to other records. ICM can join it with a record that is almost the same, and the excerpt of that record is then replaced. So a restore first saves the present records of the topic to another backup file. When the server rolls up the topic after a store, the restore stops for that topic. The backup names its server, and a restore into another one needs `--other-server`. The output names each record that ICM did not store as a new one.

Backup files are never deleted automatically. `llmenv clean` prints their total size.

## Part 4: doctor warnings (#2805, #4410)

`llmenv doctor` already has a memory section. Add these checks, each with one MCP call:

| Check | Call | Warning when |
|---|---|---|
| Transcript size | `icm_transcript_stats` | more than 400,000 messages |
| Transcript age | the same call | the oldest message is older than 97 days, so the cleanup job probably does not run |
| Large topics | `icm_memory_list_topics` | a topic has more than 100 memories. Name the three largest, and the `consolidate` command. |

A timeout of `icm_transcript_stats` is a warning too: the transcript store is possibly too large.
The limits are named constants. The text of each warning says what to run or where to look.
The transcript age check applies only when the active memory server is remote or shared, and `session_log.transcript` is on.

## Answers to #2805

- Decay does not remove memories. It lowers their weight, and records pile up. Part 2 and part 3 cover that.
- ICM has no way to mark a memory as replaced by a newer one. Part 3 drops such notes in a merge. A real marker is upstream work.
- Transcripts are never pruned. Part 1 covers that.
- The scope-context topic has 7 records, so it needs no cleanup now.
- No scheduled job is necessary in llmenv.

## Documentation

- `website/docs/configuration.md`: `prune_after`, with "(added in v3.16.0)", and a changed text for `retention` and `auto_prune`.
- `website/docs/commands.md`: `memory prune` and `memory consolidate`.
- `website/docs/mcp.md`: a short section on ICM growth, with the doctor checks and `cleanupPeriodDays`.
- `CHANGELOG-3.md`: one entry for each of parts 2, 3, and 4. Then run `scripts/sync-changelog-doc.sh`.

## Order of work

1. Part 1, before the end of 2026, because of the 10 days.
2. Part 4.
3. #4621 with part 2.
4. Part 3.

## Left to the builder

- The names of private functions and types, and the module split.
- The exact words of the merge prompt, within the rules of part 3.

## Calls that the writer made

The owner can change each of these:

- 14 days of newest records stay out of a merge.
- Chunks of 20 records, and one summary for each chunk.
- Low memories go after 30 days, and medium after 90 days, when the ICM weight is also below 0.1.
- The row cap of 350,000, and that tool messages go first.
- No `VACUUM` in the daily job.
- `cleanupPeriodDays` stays at 365 until the owner changes it.
