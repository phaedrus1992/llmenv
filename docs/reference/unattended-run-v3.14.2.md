# Unattended run report: 2026-12-05

The integration branch is `unattended/v3.14.2`, cut from `release/3.x` at `3279623b`.
It holds 73 commits, and a review branch `fix/final-review-3-14-2` adds 8 more.
The commits are not signed yet. The user re-signs them before the push.

## Rules of the run

1. Each sprint had its own branch, cut before the first commit.
2. Each sprint passed a local review, and the repo gate (fmt, clippy, nextest, hawk, cargo deny, changelog sync, markdownlint).
3. A passing sprint merged into the integration branch with `sprint-merge.sh`, and its issues went in the done list.
4. A partial or blocked issue got an issue comment and went in the blocked list, not the done list.
5. Nothing was pushed, and no pull request was opened.
6. Every user-facing change has a changelog entry and a docs update with a version tag.

## Work merged

Memory and the MCP proxy:

- #4035 one stdio pipe serialized every memory call.
- #4212 `doctor --restart-memory-proxy` dropped `--gc`, `--all`, and `--probe-mcp`.
- #4216 the session log notice blamed the file path when the ICM record timed out.

Cache and cleanup:

- #4200 an unreadable folder that llmenv wrote is healed to `0700` before it is listed.
- #4225 five more listings heal the same way (code index folder, `claude-<uid>` folders).
- #4208 the `lsof` sweep no longer resolves host names.
- #4198 the skill copy skips generated tool output.
- #4227 (part) a far-future modification time gives way to the change time for rebuildable entries.

Hooks, locks, and notices:

- #4040, #3913, #4231 detached jobs, the drainer, and checkpoint-less jobs run under a job lock.
- #4232 a resume no longer writes back a checkpoint that the job finished.
- #4197, #4226 one notice for a loop whose items fail alike.
- #4217, #4233 notices name the part that failed and hold no error text.
- #4237 tests for the consolidation recall and model call notices.
- #4234, #4218 a hook that repeats is written once on opencode, Claude Code, and Crush.
- #4210 a hook merge no longer keeps two `/tmp` guard entries.

Guards and tests:

- #4062, #4061, #4057 the tmp-guard hook fails closed and reads more writers.
- #4211 config-guard registers on Crush.
- #4059, #4058, #4209 dispatch test, CC 8 splits, and five stale integration tests.

Tasks and config:

- #3910, #4229 a bad task or session timestamp heals to the file time, with one notice.
- #4043 doctor and task displays no longer show idle 0 for a future timestamp.
- #3931 a bundle hook handler `timeout` reaches the generated settings.
- #4228 (part) an MCP key that the transport drops is an error, and a plugin hook `timeout` reaches opencode.

## Work not done

| Issue | State | Why |
| --- | --- | --- |
| #4228 | partial | `deny_unknown_fields` on the user structs and the engine-specific keys need an owner policy. |
| #4227 | partial | The 30 day limit for a session log and a state file needs an owner decision. |
| #4238 | blocked | A read-only command changes the mode of an unreadable folder: add a heal mode, or document it. |
| #4239 | blocked | An unreadable bundle subfolder stops the merge: skip it or fail with its name. |
| #4230 | blocked | Owner decision: heal `last_activity` or keep the cannot-tell refusal. |
| #4132 | blocked | An unhealable unreadable folder needs a design, because skipping it fails open. |
| #4073 | blocked | A CI rerun on `release/4.x`, which the run cannot trigger. |
| #4060 | blocked | The test seam needs a design, and the owner put it outside v3.14.2. |
| #3633 | blocked | No change until rtk-ai/icm#575 ships a cut signal. |

## Review of the whole branch

Six analyzers ran in strict mode over the 122 changed files.
They gave 0 P0 findings, 2 P1 findings, and 24 P2 findings, and the inline hunter gave 3 low-confidence notes.

Fixed on `fix/final-review-3-14-2`:

1. Property tests for the heal boundary, the heal marker name, the far-future stamp rule, and the hook purge.
2. A heal notice cuts and cleans the record name, and the trace failure notice holds no error text.
3. `strip_unsafe_chars` removes U+FE00 to U+FE0D and six invisible fillers.
4. A `native_hooks` entry that replaces a fail-closed hook and sets another `onFailure` is logged.
5. The Crush config guard prints one JSON envelope for a call with several files.
6. A far-future cache staging folder ages from its change time.

Filed as issues:

- #4238 a dry run and the doctor summary change the mode of an unreadable folder.
  The strict session listing, which the status line also reads, joins it: a heal there needs a read-only mode first.
- #4239 one unreadable bundle subfolder stops the whole merge.
- #4227 and #4132 got a comment for the sites that need an owner decision.

Dismissed after a check against the code:

- Hung-holder notice and `take_unfinished` in `job_lock.rs`: they serve #4040 and #4232, and tests cover them.
- The cross-process heal marker: #4229 requires one notice for each bad value across runs.
- Error text in `merge_cache.rs`, `last_words.rs`, `stop.rs`, `proxy_ops.rs`, and `spool.rs`.
  These run in a hook process, and only a detached child spools its notices.
- The throttle cache reader: a far-future file is fetched again and rewritten, so nothing stays pinned.
- The two Semgrep `temp-dir` findings: both are INFO severity in test code.

Not fully covered:

- The silent-failure hunter ran out of budget and read about half of the diff.
  The security audit and the variant hunt covered the adapter, `tmp_guard`, and `cli` files it skipped.
- Semgrep could not parse about 11 Rust files, and 4 rulesets timed out on some of them.
  Clippy with `-D warnings` covers those files for the rules that matter here.

## Lessons

1. A fix to one listing needs a search for the other listings with the same call, or the next review finds them.
2. A notice that goes to a spool must hold a fixed text, and the error belongs in the log.
3. A property test of a pure function found nothing here, but it fixes the boundary for the next change.
4. A review finding on a "documented as deliberate" choice needs the cited issue read before a dismissal.
5. A gate run on a working tree that is edited at the same time tests a mix, so branch first.

## What the user must do

1. Unlock the signer, so the commits can be re-signed.
2. Reply on #4228, #4227, #4230, #4132, #4238, and #4239 with the policy the issue asks for.
3. Run `scripts/resign.sh` when the signer is unlocked.
4. Say whether to push and open one pull request.
