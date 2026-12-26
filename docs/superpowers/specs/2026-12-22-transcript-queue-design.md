# One transcript queue, with grouped tool records

Status: approved by the owner on 2026-12-22.
Base branch: `release/3.x`, after #4503 merges. Milestone: `v3.16.0`.
Issues: #4183, #4341, #4469, #4493, #4495, #3634, #2804.

## Intent

llmenv records each session event in ICM, so that an agent can search old work.
Today one background process starts for each event. When ICM is slow, records are lost or pile up on disk.
The owner wants fewer writes, no lost records during an outage, and no hook that fails because of ICM.

## What we measured

On one Mac, on 2026-12-22, with the default settings:

- 9,665 waiting jobs and 9,726 lock files in `state/checkpoints`. On 2026-12-18 there were 11,422 files in total.
- 3,406 of the waiting records are from the last 24 hours. ICM got 37,794 messages in 19 hours.
- 92% of the messages are tool calls or tool results. The average message is about 2.2 KB.
- No waiting record is older than 7 days, apart from one file. The 7-day limit works, and that is why `llmenv clean` found nothing to remove.

Answers to the open questions of #4495:

- `spawn_record` in `src/session_log/detached.rs` writes one checkpoint for each event, and deletes it only after ICM accepts the record.
- A session start resumes 20 old jobs at most, so a failed burst never drains.
- Each job leaves a lock file when its process ends without success.

## Goals

1. One path: each event goes to a local queue, and one sender works through it.
2. Tool events that follow each other become one record.
3. An outage of ICM of up to 7 days loses no record, and fails no hook. The size limit in part 3 is the one exception.
4. The agent hears about an outage one time per hour, not one time per event.

## Non-goals

- A batch call in ICM. That is #4620, and the sender can use it later.
- Queued memory stores of the hooks (`icm-store` jobs). They keep their own retry.
- A change to the local log file of `session_log.file`.
- The compact form of a tool event. Each event keeps its text and its size limit.

## Anti-goals

- A record that is stored again and again while ICM is slow.
- A sender that competes with the recalls of a prompt.

## Approaches

| Approach | Tradeoff | Decision |
|---|---|---|
| A. Queue plus grouped tool records | Fewer writes and rows. A search hit shows a group and not a single call. | The owner picked this. |
| B. Queue only | Simpler. The number of rows stays the same. | Rejected. |
| C. A batch call in ICM | Fewer requests, the same number of rows. Needs an upstream change. | Also wanted, as #4620. |

Where the queue lives:

| Storage | Tradeoff | Decision |
|---|---|---|
| One job file for each event, as #4035 and #4503 built it | Tested code. Each scan reads and parses each file, and 7 days of an outage are about 340,000 files. Each job also needs a lock file. | Kept only to finish old jobs. |
| One log file for each session and server | New code. An append is cheap, the order is given, and a group is a run of lines. | Picked by the writer. |

## Part 1: the queue is the only path (#4341, #4495)

### The queue file

The folder is `<state_dir>/transcript-queue/`, owner-only. Each pair of engine session and memory server has two files:

- `<session id>-<server key>.jsonl`: a first line with a random queue id, and then one event on each line. A session id that is not a valid short name is replaced by its hash.
- `<session id>-<server key>.pos`: the queue id, the byte position up to which ICM has the events, the range and request id of the record that is on its way, the failed attempts of that record, and the time of the last attempt.

The server key is a short hash of the scheme, host, port, and path of the server URL. A URL can hold a password or a token, so the URL itself is never written to the queue, the links, or a notice.
A line has the event, the project, and the start metadata of the transcript. The sender needs no working folder, so an event survives the removal of its folder.

The hook takes the lock of the folder (`transcript-queue.lock`, beside the folder and never deleted), appends the line, and frees the lock. It waits 1 second at most. After that, the queue counts as "cannot be written". The hook does not call ICM and does not wait for the sender.
A line is at most 64 KB. For a larger event, the hook first drops `trace_fields`, then `fields`, and then shortens `content`, with a mark that says so.
The sender ignores a last line with no line end, because a crash can leave one. The next append starts on a new line.

### The sender

`llmenv session-log-drain` keeps its name and its one lock (`transcript-drain`). Each queued event and each session start tries to start it.

1. It loads the config, and computes the server key of each memory entry, also of those in bundles. This gives the URL for each queue file, with the token of today.
2. It goes through the queue files, oldest unsent event first. A file whose key matches no entry is skipped.
3. Before it sends a record, it writes the range and the request id to the `.pos` file. A run that finds such a range sends exactly the same range with the same id again.
4. After ICM accepts the record, it writes the new position. Each write of the `.pos` file is atomic.
5. When the position is at the end of the file, it takes the lock of the folder, checks the length again, and deletes the `.jsonl` file first and the `.pos` file second. A `.pos` file whose queue id does not match is old: the sender ignores it and removes it.

The write breaker gets one state file for each server key. A failure that is not the fault of the record ends the work for that server in this run, and counts for its breaker. The run goes on with the files of the other servers.

A run ends when nothing is ready, when each server with waiting events failed or has an open breaker, or after 5 minutes. It waits 200 ms between two records, as today.

### What goes away

- `spawn_record` and the use of the hidden command `session-log-record`. The command stays for one release, because a process of the old version can still start it.
- `session_log.transcript.queue` has no effect. The key stays valid, and `llmenv doctor` says that it can go when it is `true`.
- A session start no longer resumes `session-log-record` jobs one by one.

### Old jobs

The new version writes no `session-log-record` job. The sender and `llmenv drain` finish the jobs that the old version left, and then the queue, also when a job fails, with the code of #4503 and its rules. When the transcript of an old job is gone from ICM, the job is dropped with the notice of today.
The age prune of a session start removes each `session-log-record-*.lock` file after 7 days.
The links of the new version are in a new file, `transcript-links.json`, with the session and the server key as the key. When it has no link, the sender reads the old `transcript-sessions.json`, but never writes it, because the old version would call the new form corrupt.
Old and new processes therefore do not damage the files of each other. When both run in one session during an upgrade, that session can get two transcripts. This is accepted.
`llmenv drain` works on both, and its counts name both.

### When the queue cannot be written

The event is lost for ICM, and the hook does not fail. The agent gets one notice for each session. `session_log.file` still has the event.

## Part 2: grouped tool records (#4183)

The sender joins the next lines of one session file into one record while all of these are true:

- The role is `tool`.
- The joined text is at most 16 KB. One event that is larger goes out alone.

A group is ready to send when the next line does not fit into it, or when its oldest event is 60 seconds old. A prompt, a reply, and a stop event have another role, so each one closes the group.
A group that is not ready stays in the file. The next event of any session starts the sender again, so a group of a dead session goes out then.

Text of a group, one part for each event, in event order:

```text
[2026-12-22T17:02:11Z Bash tool_use] cargo nextest run
[2026-12-22T17:02:40Z Bash tool_result] 6745 tests run: 6745 passed
[2026-12-22T17:02:44Z Read tool_use] src/session_log/queue.rs
```

- `role` is `tool`.
- `tool_name` is the name, when all events have the same one. Otherwise it is the different names, joined with a comma.
- `tokens` is the sum of the events that have a value.
- `metadata` has `grouped: true`, the number of events, the first and last time, and one request id for the record. ICM cuts metadata at 8 KB, so the `fields` of each event are left out. The text has the time, tool, and kind of each event.

An event that goes out alone keeps the format of today. Its metadata gets the event time, because ICM stores the time when the record arrives, and a queued record can arrive hours later.

### Double records

The position in the `.pos` file replaces the seen set for transcript records.
Two cases can still store a record two times, and the design accepts both:

- A crash after ICM accepted a record and before the sender wrote the position.
- A timeout after which ICM still stores the record. ICM waits up to 30 seconds for its database, so the sender waits 35 seconds for an answer, where the child of today waits 5. It is a background process, so the wait delays nobody.

Both copies have the same text and the same request id, because the range is saved before the send. #4620 asks ICM to refuse a second copy.

### Expected effect

At 2.2 KB for each event, a full group holds about 7 events. Small groups at the end of a turn lower that number. The gain is therefore an estimate, and the first week after the change measures it with `icm_transcript_stats`.

## Part 3: outages (#4493, #4469)

The hook only writes to the queue, so ICM cannot fail it.

**Transcript start.** Today the hook starts the transcript in ICM at session start. When that call fails, no event of the session is recorded for 10 minutes. The sender does it instead:

1. It looks up the link for the pair of engine session and server key. With no link, it starts the transcript and saves the link. No marker is needed, because one sender runs at a time. One session that uses two servers gets one transcript on each.
2. The start runs under the write breaker, like a record. When it fails, the events stay in the queue, and a later run tries again. The breaker limits how often that happens. #4469 therefore needs no back-off steps, and the failed marker goes away.
3. When a start times out, ICM can still create the transcript. That leaves an empty one, which the cleanup job of the data cleanup design removes after 7 days.
4. When ICM says that a transcript no longer exists, the sender removes the link and starts a new one for the same record.

A session start makes one ICM call fewer, inside its 5 second budget. A link that the old version wrote counts for the present server of the session.

**Which failure counts.** Only an MCP tool error, an answer in which ICM itself refuses the record, uses an attempt, and at most one in each hour. After 3 attempts, the sender skips the record, writes the cause to the log, and gives one notice.
A full disk or a locked database of ICM also looks like a tool error. The limit of one attempt in each hour keeps that loss at one record for each session in 3 hours.
Every other failure keeps the record with no limit on tries: no connection, a timeout, each HTTP error (also 401, 403, 404, and 429), and an open breaker.
`McpHttpClient` needs a typed error for a tool error, so that the sender does not compare text.

**Limits.** An unsent event is deleted after 7 days. A queue file that got no new line for 7 days is deleted as a whole, also when its last line is damaged. The queue folder holds 1 GB at most, which is about 9 days at the present rate. When it is full, the hook drops new tool events and keeps all other events, and a notice says so.

**Notice.** The first failure of an outage gives one notice, and then one each hour while events wait:

```text
llmenv: the memory server does not accept transcript records. 312 events wait on disk, the oldest for 2 hours. llmenv keeps them for 7 days. Fix: run `llmenv doctor` to check the memory server.
```

After the outage, one notice says that the queue is empty again. `llmenv doctor` shows the number of waiting events, the age of the oldest one, and the host of the server that they wait for. When no memory entry has that server key anymore, doctor says so: the events wait until the server is in the config again, or until the 7 days end.

## Part 4: notices of a background process (#3634)

A background process gives its notices to the agent through the folder `notice_spool`. When that folder cannot be written, nobody hears about it.

- Each hook that starts a background process first checks that it can create and remove a file in `notice_spool`. On a failure, the hook gives the notice itself, with the folder and the cause, one time for each session. The background process still starts.
- `checked_checkpoint` also writes its message to the detached log file when no state folder exists. When the log file cannot be opened either, the process exits with an error code. The parent does not wait for it, so the check above is the real signal.

## Part 5: a failed memory store of the agent (#2804)

#2804 asks for a hint when ICM comes back. A hint is not necessary when llmenv saves the store itself.

- When the agent calls `icm_memory_store` and the call fails because ICM is not reachable, the `PostToolUseFailure` hook has the arguments of the call. The hook writes them to an `icm-store` job, and tells the agent: "llmenv saved this memory and stores it when the memory server answers. Do not store it again."
- The job sends the arguments with no change. A new job field tells this form from the present one.
- After the sender stores its first transcript record in a run, it also resumes the waiting `icm-store` jobs. Today only a session start does that. With the transcript off, the session start stays the only moment.
- A store that timed out can be in ICM already. ICM joins a new memory with one that is almost the same, when its embedding model runs. Without the model, a second copy is possible, and this is accepted.
- A call that ICM rejected, such as one with a missing field, is not queued. The agent must fix it.
- Recalls are not repeated. Their moment is over.

**Check this first:** nobody has confirmed that Claude Code runs `PostToolUseFailure` for an MCP call that cannot connect, or that a server which is down at session start leaves its tools in the list. Test both with a local server that stops. When the hook does not run, drop this part and write the result on #2804.

## Tests

- 1,000 events of two sessions with a mock server: the order inside each session, the group sizes, and the total number of records.
- Each reason that closes a group: another role, 16 KB, and 60 seconds with an injected clock.
- 20 processes that append to one session file at the same time: each line is whole.
- An append between the last read of the sender and the delete of the file: the event is not lost.
- A file with a cut last line, then a new event.
- A crash before the position is written: one double record with the same request id, and no lost event.
- The server is down at session start, and comes back: one transcript, and all events in order.
- The server is down for 3 days of clock time: no event is lost, and one notice for each hour with a hook.
- One case for each failure in "Which failure counts".
- ICM lost the transcript: one new transcript, and the event is in it.
- One session with two servers, one of them dead: two transcripts, and the healthy server gets its events.
- A 401 answer from one server does not stop the other one, and a new token in the config sends the waiting events.
- No file, notice, or doctor line contains the password or the token of a URL.
- A crash between the two deletes, and then a new event of the same session: the event goes out one time.
- A retry after new lines arrived: the same range and the same request id.
- A lock that stays busy for 1 second: one notice, and the hook exits with success.
- The working folder is gone: the event still goes out.
- An event of 200 KB, and a group of 500 very small events: the metadata stays below 8 KB.
- Old jobs of version 3.15.0, with and without a held lock, and an old process that runs at the same time.
- A queue folder that cannot be written, and a full one: the hook exits with success and gives one notice.
- A property test: for each event list, the groups hold each event exactly one time and in order.
- `notice_spool` cannot be written: the agent hears it from the parent.

## Documentation

- `website/docs/configuration.md`: `session_log.transcript.queue` has no effect since v3.16.0.
- `website/docs/mcp.md`: the queue, the groups, and what happens in an outage, with "(added in v3.16.0)".
- `website/docs/commands.md`: `llmenv drain` works on the new queue too.
- `website/docs/troubleshooting.md`: the new notice.
- `CHANGELOG-3.md`: entries for the queue as the default, the groups, and the outage behavior. Then run `scripts/sync-changelog-doc.sh`.

## Order of work

1. Merge #4503, and run `llmenv drain` one time. At 5 records each second, 9,665 records take about 32 minutes.
2. Parts 1 and 3 together, because the new queue needs the transcript start in the sender.
3. Part 2.
4. Part 4.
5. Part 5, after its check.

## Left to the builder

- The names of private functions and types, and the module split.
- How the clock reaches the code in tests.
- How the hook counts the size of the queue folder without a full scan for each event.

## Calls that the writer made

The owner can change each of these:

- One log file for each session and server, in place of the job files.
- 16 KB and 60 seconds for a group.
- 7 days and 1 GB for the queue.
- One notice for each hour.
- The old setting `queue: false` has no effect.
- Part 5 saves a failed memory store, and gives no hint.
