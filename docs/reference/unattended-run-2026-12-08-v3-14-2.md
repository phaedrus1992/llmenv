# Unattended run report: 2026-12-08

The integration branch is `unattended/local-main`, based on `release/3.x`.
It holds one merge commit for each sprint and the commits of the sprint branches.
The commits are not signed yet.
The user re-signs them with `scripts/resign.sh` before the push.

## Rules of the run

1. One branch for each sprint, created before the first commit.
2. A full test run (`verify`) and the pre-push gate (`prek --hook-stage pre-push`) before each local merge.
3. No push, no PR, and no signing workaround during the run.
4. Every user-facing change has a changelog entry in `CHANGELOG-3.md`, and a tagged section in `website/docs/`.
5. A design question that needs the owner becomes a comment on the issue, and the issue is blocked.

## Work merged

Claude Code adapter settings:

- #4268 sprint: #3355, #3738, #3356. They cover subagent effort and three permission booleans.
- #4270: warn when `default_mode` is set and opencode or Crush is active.

Release and docs:

- #3937: catch a package that depends on itself before a release.
- #4187, #3741, #3358: Claude Code env var and settings references.

Task tracker:

- #3635, #3901: shared bounded lock and cycle walk, and batch forms of `llmenv task`.
- #4230: the session-start refusal names `--resume <id>` for an unreadable `last_activity`.
- #4273: a saved close survives a failed audit note.

Cache, merge, and hook robustness:

- #4238: a dry run and the cache summary change nothing.
- #4132, #4227: a far-future stamp no longer pins a tree, a log, a state file, or the throttle cache.
- #4254: the unreadable-folder notice names the folders and shows once a day.
- #4239: an unreadable bundle subfolder is skipped with a notice.
- #4265: the memory proxy restart escalates to SIGKILL.
- #4266: `llmenv doctor --replay-jobs` replays the jobs that gave up.

## Work not done

| Issue | State | Why |
| --- | --- | --- |
| #4260 | Partly done | Every engine gets the same `TMPDIR`. The owner must say which processes see `LLMENV_TMPDIR`. |
| #3740 | Blocked | Needs the resume command of the Claude session. |
| #3902 | Blocked | See the comment on the issue. |
| #4264 | Open | A forward-merge conflict issue. It waits until this PR merges. |
| #4286 | Open | Permission rules and permission event logging. The owner takes it separately. |
| #4287 | Open | Warnings for keys that an engine drops, split from #4228. |
| The other open features | Open | Not reached. Mostly features and enhancements. |

The first review run blocked #4253, #3997, #4258 and #4228.
Later sprints of the same run finished them with the owner's answers.

New issues from the run:

- #4274: share a once-per-day marker helper, and route the other repeating notices through it.
- #4275: decide whether the 30-day far-future limit is a config key.
- #4276: sweep the readable entries of a tree that has an unreadable subfolder of another user.
- #4277: decide whether an unreachable memory server uses an attempt, and whether the prune deletes unrun jobs.

## Review of the whole branch

The strict `nbl-dev:pre-pr-review` ran over `release/3.x..HEAD` (84 files) with six analyzers.
All six analyzers ran: semgrep, over-engineering, silent-failure, security, property-test gap, and variant bug.
Semgrep found 2 items in `apiiro-obfuscation-rust`, and they match the closure that earlier runs dismissed.
Semgrep skipped some Rust files because of parser errors and rule timeouts, so Rust coverage is partial.
The analyzers gave 1 P1 and 10 P2 findings.

Fixed, each in its own commit:

- P1: no YAML roundtrip property for `Permissions` and `NativePermissionRules`. Added.
- The notice state folder was created with the umask mode. It uses `create_dir_owner_only` now.
- The bundle subfolder skip covered every read error. It covers a permission refusal only.
- A later failure in `task done` hid a lost audit note. The audit failures join every exit path.
- `--replay-jobs` skipped unreadable checkpoints, and named a busy lock for every lock failure. Both fixed.
- The proxy kill comment now names the residual pid reuse window.

Filed: #4278 for the group-kill leader check in `src/consolidation/mod.rs` and `src/mcp/probe/stop.rs`.
Both files are outside this branch.

Dismissed, with the reason:

- A missing property test for `trusted_stamp`. `src/materialize/cache/mtime/trusted_stamp_props.rs` holds three properties.
- Duplicate code in `kill_proxy` and `stop_proxy`. The shared parts are extracted, and the signal differs.
- Containment booleans resolve by highest precedence, as every scalar does.
  A bundle comes from the user's own config folder, so a cloned repository cannot add one.

## Second review

After the sprints for #4258, #4253, #4228, #3997 and #4260, a second strict review ran over `8e195fb3..HEAD`.
Five analyzers ran: over-engineering, silent-failure, security, property-test gap, and variant bug.
Semgrep was skipped for this range.

Fixed, each in its own commit:

- P1: the `Read` rule covered the config folder with the sign-in files. It covers the content folders now.
- P1: the retention sweep did not look at an item again under the lock. It skips an item that changed after the plan.
- P1: an abandoned blocker or parent was not settled. It counts as settled now.
- The session finish counted abandoned tasks as done, and its text said "untag".
- A non-forced close from `open` left no note.
- The doctor report hid an unreadable task store, and a stamp that did not parse was never named.
- The nested key check reported `capabilities.advisor_size`, which serde reads and never writes.
- The shared temp folder was created with the default mode, and its errors had no path.
- Property tests for the account read and the nested key scan.

Dismissed, with the reason:

- A task with no session is abandoned at once. The owner decided that on #4253.
- The `Limits` type. It holds the conversion from config to durations in one place.
- The `autoMode` text names paths that llmenv wrote itself.

## Lessons

1. A hook that blocks a command blocks all of it, so a heredoc in it is not written. Use the Write tool first.
2. `gh` and a `$VAR` program name in one command trip the identity guard. Split them into two calls.
3. Output over about 2 KB from the Bash tool is saved to a file. Read in chunks of 60 lines.
4. A test that needs an old change time cannot set one, so give the code under test a `now` argument.
5. A markdown line over 120 columns fails the commit hook. Put one sentence on each line.
6. An issue may be fixed by an earlier sprint. Check `git log -S` before the work.

## What the user must do

1. Read the blocked issues #4260, #3740, and #3902, and answer each comment.
2. Unlock the signer, and say so.
3. Give the go-ahead to push the branch and open one PR.
