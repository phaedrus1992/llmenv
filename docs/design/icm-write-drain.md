# Keep memory writes from piling onto a slow ICM server

## Problem

Many Claude sessions call one ICM server.
The server answers a bare request in milliseconds, but tool calls slow down under load.
Each write job (`icm-store`, `session-log-record`) waits one call timeout, and a queued job is dropped after 3 failed attempts.
That drop is the transcript loss.
`resume_pending` also started up to 20 detached record processes at each `SessionStart`, which added load to a server that was already slow.
Recall already has a circuit breaker (#3896) and a time budget (#3899).
Writes had neither.

## Goals

1. A slow server does not stall a hook and does not lose a transcript.
2. One process per machine replays the transcript queue.
3. A sick server costs one wait per breaker window, not one wait per job.
4. The change reuses the checkpoint files, the job locks, the breaker, and the transcript drainer (#4035).

## Non-goals

- Calling ICM directly on the ICM host (#3105, 3.16.0).
- A second drainer or a long-lived daemon.
- Making the transcript queue the default (#4341), and sharing the breaker state machine code (#4342, #4339).
- A config key for the timings. The values are constants until a user needs them.

## Approaches

1. A drain daemon. One more process to keep alive, and a crash stops the drain.
2. A drainer that a hook run starts behind a lock. No new daemon, and it reuses existing parts. **Chosen.**
3. Longer write timeouts and more attempts. Slow writes hold more server threads and make the load worse.

The transcript drainer of #4035 already is approach 2 for transcript records.
The first version of this design assumed no drainer existed.
The build extends the existing drainer, and adds the breaker and the attempt rule that it lacked.

## Design

1. **Write breaker.** `recall_breaker/write.rs` runs the state machine of the recall breaker with its own state file, `write-breaker.json`.
   `guard_write` skips the call while the breaker is open.
   A timeout or a refused connection counts as a failure.
   An error that the server sent back leaves the breaker as it is.
2. **Where it applies.** Every write path calls ICM through `guard_in`: the per-event record child, which is the default transcript path, the transcript drain, the `icm-store` job, and the consolidation store.
   An open breaker ends a drain with no notice, because the breaker already told the agent.
3. **Attempts.** A skip or a slow-server error does not use up an attempt.
   The drain keeps the job and its count (`settle_failure`).
   The `icm-store` job and the record child give back the attempt that the resume counted (`give_back_resume_attempt`, which never goes below attempt 1).
   A proxy variable adds a note to a send error. `ProxyNoted` keeps the original error, so the classifier still sees the timeout.
   Any other failure counts, and the drain drops a job after three of them.
4. **No stampede.** `resume_pending` hands the transcript jobs to the one drainer.
   It starts the drainer once for the whole queue, and it does not count an attempt for these jobs.
   The drainer holds the `transcript-drain` lock, so a second drainer exits at once.
5. **Age limit.** A job that gives its attempt back never reaches the attempt cap, and each resume rewrites its file, so the file age does not end it.
   `Checkpoint::created_at` records the first run, and a job older than seven days is dropped as unrunnable (`unrunnable_reason`).
6. **Backlog.** The drainer works through an old backlog at its normal pace of 5 records a second, 50 records in one run.
   A job whose working directory is gone is still dropped with a notice.

## Failure modes

1. **The drainer is killed or crashes.**
   The lock is an OS file lock (`try_lock_state_file`), so the OS releases it when the process exits.
   No stale lock is possible, and the next event or session start starts a new drainer.
   A job deletes its checkpoint only on success, so the job in flight stays on disk.
   The drain counts an attempt only after a failed record returns, so a kill uses none.
2. **The drainer hangs and does not exit.**
   The OS does not release the lock of a live process, so no second drainer starts.
   Each call has a timeout, and one run writes at most 50 records, so a run is bounded.
   A hook run that finds the lock busy does not kill the holder, because a reused pid could name another process.
3. **A lock file stays in the state folder.**
   The file holds no state, and `job_lock::prune` removes old lock files.

## Tests

- The breaker opens after the threshold, and the next write is skipped without a call.
- An error that the server sent back does not move the breaker, and a success closes it.
- A drain that the breaker stopped is quiet, and the job keeps its attempts.
- A slow server does not drop a queued record, however many drains fail.
- The `icm-store` job, the record child, and the consolidation store make no call while the breaker is open, and a job gives back its attempt.
- A proxy note does not hide a timeout from the classifier.
- The state file is replaced atomically, and a link at its path is not followed.
- A job older than seven days is dropped by age.
- `resume_pending` starts the drainer once and does not count an attempt for transcript jobs.

## Docs

- A changelog entry under `[Unreleased]`.
- `website/docs/mcp.md` describes the write breaker, tagged `(added in v3.15.0)`.
