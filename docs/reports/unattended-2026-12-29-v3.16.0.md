# Unattended run report: 2026-12-29

- Branch: `unattended/local-main`, from `release/3.x`.
- Commits: 124 sprint commits with 37 merge commits, then the report and the review fixes.
- The commits are not signed yet. Step 1 of the last section signs them.
- Nothing is pushed, and no PR is open.
- `origin/release/3.x` has 28 commits that this branch does not have. Merge it before a PR.

## Rules of the run

- One branch for each sprint, and a merge into the integration branch.
- The `verify` gate passed before each commit.
- A review ran before each merge, under the stop rule of the project.
- The `verify` gate covers the root package only, not the crates in `crates/`.

## Work merged

57 issues. The issues stay open on GitHub until a PR closes them.

### adapter

- #2763 test(adapter): compare ICM tier lists with the tools a served icm reports
- #4437 doctor: warn that Claude Code 2.1.347 stops loading ~/.claude instructions when CLAUDE_CONFIG_DIR...
- #4643 A corrupt settings.json that is set aside replaces an earlier set-aside copy
- #4672 adapter, cli: split opencode materialize (CC 97) and run_export_core (CC 21)
- #4700 A removed native settings key stays in an existing settings.json
- #4758 opencode: hooks and config checks miss the MCP servers of plugins
- #4774 claude_code: a dropped native modelSettings entry stays in settings.json

### ci

- #4785 ci(forward-merge): an edit to .cargo/mutants.toml stops the cascade

### config

- #4038 Config keys for the recall time budgets
- #4438 Claude Code sandbox changes in 2.1.341-2.1.346: credential hiding, allowNewRepositories, bwrapPath
- #4483 Support per-plugin version pins and version checks for Claude plugins
- #4746 merge: a bundle memory entry cannot use a host of the top-level host table
- #4773 config: three paths read only one of the two host tables
- #4776 config: hooks, mcp ls, and doctor miss hosts of capabilities.host
- #4781 A capabilities.features.memory entry is ignored when no bundle fires
- #4782 capabilities.features.context_mode does not add the context-mode plugin
- #4783 capabilities.features in config.yaml is handled differently from the root block in four places
- #4784 doctor: codebase_memory orphan checks report twice and miss used tags
- #4786 features.context_mode in a bundle.yaml does not add the plugin
- #4787 validate: reject a native modelSettings that is not an object of objects
- #4795 status data ignores a bundle context_mode, and a doc comment is misplaced

### docs

- #4440 docs: add the Claude Code 2.1.336-2.1.347 env vars and settings to the reference
- #4588 website: parse5 DoS alert in the docs site lock file

### hook

- #2804 investigate: hint the agent to retry failed ICM actions once ICM reconnects
- #2908 session log: stop recording what the model never saw, and keep truncated records valid
- #3634 Report a spool write failure to the parent agent
- #4195 icm: bring the main recall under the 1.5 s hook budget
- #4341 Decide whether the transcript queue becomes the default
- #4412 icm: turn-start recall overruns its 1.5s budget on every turn
- #4469 Back off a failed transcript start in steps
- #4493 Queue log records locally and backfill when ICM is back
- #4559 Add a mixed-failure property test for drain_reporting and trim two small leftovers
- #4593 hook: serve the last successful recall from a local cache when the server fails
- #4641 Drain cleanup: one tally for unreadable job files, and stop the drain when stdout is closed
- #4646 Drain lock file owner: leftovers of the last review rounds (lock leak, drainer notice, property t...
- #4648 hook: report a slow or failing memory server once, not on every hook
- #4649 hook: the idempotency lock notice reports a fallback that needs no action
- #4655 Drain review leftovers 3: silent prune errors, an unexplained notice, and single-use types
- #4656 Drain review leftovers 4: lock identity races, a stale holder text, and test gaps
- #4657 Drain review leftovers 5: a resume that removes a running job, and a missing cfg gate
- #4685 export: the shell hook exports on every prompt after you leave a project
- #4690 plugins: a session start during plugin-sync can lose the version record
- #4699 A consolidation job with a deleted folder gives the wrong lock name
- #4772 test: the check-stale test of post_materialize cannot fail
- #4775 session log: a cut can make a short string longer
- #4792 consolidation: a failed project lookup is stored as the lock key
- #4793 session start: a temp folder error is reported only one time a day
- #4794 session start: a folder error and an lsof failure together hide the folder error
- #4796 the state lock trace reports no wait time when the lock file is removed on each try

### mcp

- #4183 batch agent transcripts instead of writing one record per event

### other

- #4435 root: fix the katex security alert in package-lock.json
- #4660 ci(forward-merge): check the tool config before the conflict path runs cargo
- #4666 session log: a record that another process took is reported as lost
- #4668 temp folder: the stale hint, doctor, and the sweep report miss one of the two folders
- #4669 review leftovers of the v3.16.0 bugfix sprint
- #4671 memory: point doctor and docs to icm transcript prune (icm 0.11.12)

### task

- #2902 task: tasks added by nested skills queue behind the parent task and get force-closed

## Work not done

### Blocked

| Issue | Why |
| --- | --- |
| #2432 | files an issue on rtk-ai/icm; needs the owner's go-ahead, draft is in the issue body |
| #4442 | live check passed; owner picks: close on it, or add mcp-proxy to CI for a test |
| #4447 | owner runs the benchmark against a second ICM server |
| #4748 | owner must pick option 1, 2 or 3; recommendation: 2 |
| #4605 | source answers posted; the benchmark needs a database copy from the owner |
| #4619 | source answers posted; benchmarks need a database copy from the owner |
| #4598 | needs a Renovate dry run: enabled=false can stop security PRs |
| #4502 | merged locally; the my-llmenv hook replacement (my-llmenv#1110) and 3 design differences need the... |
| #4448 | tracker: closes when its items close and the #4447 latency target passes |
| #3345 | owner: move the MCP layer to v4.1.0 or keep it in 3.16.0 |
| #3104 | owner: same question as #3345 |
| #4771 | needs unsafe code or a documented limit; owner picks |
| #4642 | item 1 needs a decision: refuse the spawn or use the default state folder |
| #4640 | items 5, 7, 8 and 13 need a decision or a design; the rest are done |

### Not started (37)

The user stopped the run after the sprint of #4648.

- #1539 ci: required code-scanning check can go stale before merge (ephemeral merge-ref SARIF)
- #2955 Bound the remaining unbounded reads of plugin, setup, and state files
- #2980 opencode config: unknown roles, providers, and api_type fail silently
- #2981 MCP tier tables: unverified downgrade, no live-list check, plugin namespace gap
- #2990 Crush: a scoped deny becomes a prompt with no agent-visible notice
- #3227 Semgrep skips changed files and its SARIF ignores the diff filter
- #3631 Suppress the resume notice only on verified subscription auth
- #3632 Route detached notices so a job cannot reach another project
- #3922 task: bind the engine process id of a session to its start time
- #3923 task: reminders, tracking, and the status line use the conversation id alone after /clear
- #4018 config-context: 7 s on a laptop, not reproduced here
- #4019 Test leaks a handle under nextest load (crush property test)
- #4020 Crush: verify and escape other expanded fields (args, headers, url)
- #4021 Verify env expansion in the Claude Code and opencode adapters
- #4201 materialize: skip source files that the skill .gitignore excludes
- #4243 tests: 30 surviving mutants in the v3.14.2 changes
- #4333 Session log record notices for a spawn failure and a missing state folder repeat on every event
- #4339 Share breaker fixes: half-open probe, answered-error reset, update lock
- #4340 Give back the resume attempt of a consolidation job on a slow server
- #4411 llmenv doctor errors on disabled adapter cache directory
- #4439 statusline: context percentage and token budget use different windows since Claude Code 2.1.336
- #4480 opencode plugin: hook timeout kills a process group from a bare pid
- #4481 statusline pr_refresh: a_second_taker_finds_the_lock test fails once under threaded cargo test
- #4482 session_log outage_tests: a_second_failure_of_one_session_adds_no_notice races on the process-wid...
- #4556 llmenv drain exits 0 with records still queued, and the docs say it does not
- #4557 Detached jobs refuse their checkpoint when LLMENV_STATE_DIR is relative
- #4558 llmenv drain deletes a job on a transient read error and miscounts held and stuck jobs
- #4606 recall: project filter also returns records of projects with the same name suffix
- #4615 Plugins listed in a bundle are ignored
- #4616 opencode and crush look for a marketplace plugin in the wrong folder
- #4636 llmenv task wait cannot silence the stop reminder for another session's task
- #4638 website: domutils DoS alerts in the docs site lock file
- #4639 Timing tests in hook_run::adaptive fail under load
- #4644 Third review of llmenv drain (PR 4503, head 098eacde): fail-open probe, two read paths, doc claims
- #4658 Semgrep gives no result for seven large Rust files of llmenv
- #4665 state: llmenv-wide files follow the engine state folder of the shell
- #4797 hook: the stateless and scope recall flows still report a memory outage on each hook

## Review of the whole branch

The `nbl-dev:review-code` skill did not run. With no PR it picks base `main`, which already holds the
release head, and it has no base option.
Two of its analyzers ran directly on the source diff against `release/3.x`, without the test files.

| Run | Analyzer | Result |
| --- | --- | --- |
| 1 | `rust-reviewer` | 1 Medium, 2 Low |
| 1 | `security-audit` | 1 Medium |
| 2 | `rust-reviewer` | no bug at Medium or higher |
| 2 | `security-audit` | no bug at Medium or higher |

- Fixed: `capabilities.features` skipped the config checks. A plugin MCP server lost its `cwd`.
- Filed: the Low items, in #4797, #4799 and one issue for the `cwd` warning.
- Not run: `bash-reviewer`, `property-test-gap-finder`, `truth-verifier`, `overengineering-reviewer`,
  `variant-bug-hunter`, `adversarial-reviewer`, `semgrep`, `fp-check` and `crap-score`.
- Stand-in evidence: each sprint had its own `rust-reviewer` run before its merge.

## Behavior changes to check

- opencode now starts the MCP servers of plugins (#4758).
- `capabilities.features` and a bundle `context_mode` now take effect (#4781, #4786).
- A memory outage gives one notice for each agent in a session, not one on each hook (#4648).
- A failed `lsof` or an unreadable folder changes how the stale temp hint repeats (#4794).

## Lessons

- `verify` covers the root package only, so a crate change needs its own test run.
- A file over the line cap must not grow, so new tests often need a new file.
- A review found a silent outage path that the tests did not cover (#4648).
- The memory server failed for part of the run, so some memory writes stayed queued.

## What the user must do

1. Unlock the signer, so that the run can sign the commits.
2. Say whether to push the branch and open one PR.
3. Answer the blocked issues in the table above.
4. Check the behavior changes above.
