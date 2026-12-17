# Executable State Models Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task. Do not use superpowers:subagent-driven-development (the owner forbids it). Run the work as a `dev-sprint` that hands off to `nbl-dev:ship-issue`. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Bind the lock and job state of llmenv to stateright models that CI checks, and refactor each area into a pure core that the model calls.

**Architecture:** Each area splits into a pure decision function and a thin I/O shell. A `#[cfg(test)]` model beside the code calls the pure function and checks properties over every order of the actions. A proptest test and one process-level test bind the model to the real I/O.

**Tech Stack:** Rust, stateright 0.31.0 (dev-dependency), proptest 1.12.0 (already present), cargo-nextest.

**Spec:** `docs/superpowers/specs/2026-12-14-state-models-design.md`

This plan covers areas 1 and 2 of the spec (bounded lock, store lock, job lock).
Areas 3 and 4 (task session ownership, the notice spool) get their own plans after area 2, because the spec leaves their source files to the builder.

## Global Constraints

- Base branch `release/3.x`, milestone `v3.17.0`.
- stateright is a dev-dependency only, pinned to the exact version `=0.31.0`.
- Audit the crate and run `cargo deny check` before the install. If the check fails, stop and ask the owner.
- A `Cargo.lock` change needs `scripts/gen-attribution.sh` and a commit of `THIRD-PARTY-LICENSES.md` and `website/docs/third-party-licenses.md`.
- Rust budget caps: 350 executable lines per module, 15 public functions per module.
- The integration tests are one binary, `tests/it`. A model that calls a non-public function lives beside that code as a `#[cfg(test)]` module.
- A refactor keeps the behavior. It is its own commit, before the model. The existing tests of the area pass before and after it.
- A behavior change is allowed only as a fix for a bug that a model finds. It gets its own commit, a test, and a changelog entry under `[Unreleased]`.
- Test-only and mapping-document changes need no changelog entry.
- A mapping document lives at `docs/design/state-<area>.md` and lists each model action, its Rust function, and its test.
- Each model check has a time cap that the mapping document records.

## Review Focus

- A lock file that a finished job removes between the open and the lock of a second job (the inode check in `take`).
- A thread that returns early with an error while it holds the store lock, so `HELD` and the file lock must both clear.
- Two threads that nest two different stores in opposite orders. This may end only by the ten second wait.
- A wait of zero, which must still try the lock once.
- A checkpoint that disappears while its job runs (the `RemoveCheckpoint` action of the job model, and the existing test `a_job_stops_when_its_checkpoint_is_gone`).
- A held lock that a hung job keeps past its deadline, so the notice names the holder (the existing test `only_a_holder_past_the_deadline_is_called_hung`).

## File Structure

- Modify `src/util/bounded_lock.rs`: add the pure `next_step`. Create `src/util/bounded_lock/model.rs`.
- Modify `src/task/store_lock.rs`: add the pure `entry`. Create `src/task/store_lock/model.rs`.
- Modify `src/hook_run/job_lock.rs`: add one shared pure `settle` for `run_locked` and `take_unfinished`. Create `src/hook_run/job_lock/model.rs`.
- Create `docs/design/state-bounded-lock.md`, `docs/design/state-store-lock.md`, `docs/design/state-job-lock.md`.
- Modify `Cargo.toml`, `Cargo.lock`, and the two generated attribution files.

---

### Task 1: Issues, dependency audit, and the stateright install

**Files:**
- Modify: `Cargo.toml` (`[dev-dependencies]`), `Cargo.lock`, `THIRD-PARTY-LICENSES.md`, `website/docs/third-party-licenses.md`

**Interfaces:**
- Produces: `stateright` available to every `#[cfg(test)]` module of the `llmenv` crate.

- [ ] **Step 1: File one issue per area (bounded lock, store lock, job lock)** in milestone `v3.17.0` with `bundles/base/skills/dev-sprint/scripts/create-issue.sh`. Each body links the related open issues (#3635, #4339, #3909, #3922, #3923, #3632, #2902). File two more issues, for the task session ownership plan and the notice spool plan.
- [ ] **Step 2: Audit stateright 0.31.0 in a scratch crate outside the repo.** Run `cargo tree -p stateright@0.31.0`, `cargo deny check licenses` against the repo `deny.toml`, and a check for build scripts. The crate has no build script (`build = false`). Its direct dependencies are ahash, choice, crossbeam-utils, dashmap, id-set, log, nohash-hasher, parking_lot, rand 0.9, serde, serde_json, and tiny_http. Record the result in the area 1 issue.
  Expected: every license is in the `deny.toml` allow list, and no ban fires. On any failure, stop and ask the owner.
- [ ] **Step 3: Decide on `tiny_http`.** The crate has no feature that removes it, and it is an HTTP server for the stateright explorer. State in the issue that it is a dev-dependency and never in the shipped binary. Ask the owner if the audit finds a concern.
- [ ] **Step 4: Add `stateright = "=0.31.0"` to `[dev-dependencies]`.** Run `cargo deny check`, then `scripts/gen-attribution.sh`.
  Expected: `cargo deny check` passes, and both attribution files change.
- [ ] **Step 5: Commit** the manifest, the lock file, and the two attribution files as one change.

### Task 2: Bounded lock, a pure core and its model

**Files:**
- Modify: `src/util/bounded_lock.rs`
- Create: `src/util/bounded_lock/model.rs`, `docs/design/state-bounded-lock.md`
- Test: `src/util/bounded_lock.rs` (`mod tests`)

**Interfaces:**
- Produces: `enum Attempt { Locked, WouldBlock, Failed }` and `enum Step { Done, Retry, GiveUp }`, both `Copy`.
- Produces: `fn next_step(attempt: Attempt, before_deadline: bool) -> Step` (pure, private to the module tree).
- Consumes: `lock_exclusive_within(file: &File, wait: Duration, poll: Duration) -> (u32, Result<(), LockWaitError>)` stays as it is.

- [ ] **Step 1: Confirm the baseline.** Run `cargo nextest run -E 'test(/bounded_lock/)'`. Expected: PASS.
- [ ] **Step 2: Refactor.** Change `lock_exclusive_within` to call `next_step`. `Locked` gives `Done`. `WouldBlock` before the deadline gives `Retry`, and after it gives `GiveUp`. `Failed` gives `GiveUp`. Keep the error values outside the pure type. Run the baseline tests again. Expected: PASS. Commit as a refactor.
- [ ] **Step 3: Write the model** in `model.rs` with a `Model` impl. The state holds the tries, the clock tick, and whether the lock is free. The actions are one attempt for each of the three `Attempt` values and one clock tick. `next_state` calls `next_step`.
- [ ] **Step 4: Write the properties** as `Property::always`: `a_blocked_lock_never_gives_up_before_the_deadline`, `a_failed_attempt_gives_up_at_once`, `the_lock_is_taken_only_when_it_is_free`. Add `Property::eventually("every_wait_ends")`.
- [ ] **Step 5: Write the test** `the_bounded_lock_model_holds`, which runs `model.checker().spawn_bfs().join().assert_properties()` with `target_max_depth` set.
  Expected: PASS. Then break `next_step` on purpose (return `Retry` for `Failed`) and confirm that the test fails. Restore it.
- [ ] **Step 6: Write the conformance test** `a_zero_wait_still_tries_once` (calls `lock_exclusive_within` with `Duration::ZERO` on a held lock and a free lock, and asserts `tries == 1` in both) and a proptest `real_loop_matches_the_model` over random wait and poll values.
- [ ] **Step 7: Write `docs/design/state-bounded-lock.md`** with the mapping table and the check time cap. Run `cargo clippy --workspace --all-targets -- -D warnings`. Commit.

### Task 3: Store lock, a pure core and its model

**Files:**
- Modify: `src/task/store_lock.rs`
- Create: `src/task/store_lock/model.rs`, `docs/design/state-store-lock.md`
- Test: `src/task/store_lock.rs` (`mod tests`)

**Interfaces:**
- Produces: `enum Entry { Reenter, Acquire }` and `fn entry(held: &[PathBuf], dir: &Path) -> Entry` (pure; compares canonical folders).
- Consumes: `with_store_lock<T>(state_dir: &Path, f: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<T>` stays as it is.

- [ ] **Step 1: Confirm the baseline** with `cargo nextest run -E 'test(/store_lock/)'`. Expected: PASS.
- [ ] **Step 2: Refactor.** Move the `HELD.contains` check into `entry`, and call it from `with_store_lock`. Run the baseline. Commit as a refactor.
- [ ] **Step 3: Write the model.** The state holds, for each of two threads, the stack of stores it holds, and for each of two stores, which thread owns the file lock. The actions are `Enter(thread, store)` and `Leave(thread)`, with an error variant of `Leave`. `Enter` calls `entry`.
- [ ] **Step 4: Write the properties:** `a_store_has_at_most_one_owner`, `a_thread_never_waits_for_a_store_it_holds`, `held_is_empty_when_a_thread_returns`, `an_error_releases_every_store`. Add `Property::sometimes("two_threads_nest_in_opposite_orders")` as a reachability check.
- [ ] **Step 5: Check the hypothesis** that two threads nesting stores A and B in opposite orders end only by the ten second wait. If the model reaches that state, write the test `opposite_nesting_fails_with_the_lock_path_and_a_fix`. Then fix the cause in its own commit, or file an issue for the finding.
- [ ] **Step 6: Write the conformance tests.** Proptest `real_nesting_matches_the_model` uses threads and a separate open `File` per actor. The process test `two_processes_serialize_on_the_store_lock` in `mod tests` starts two child processes with `std::env::current_exe()` and an environment variable that names the child role, and asserts that their critical sections do not overlap. It is a unit test, because `tests/it` cannot call the `pub(crate)` function `with_store_lock`.
- [ ] **Step 7: Write `docs/design/state-store-lock.md`.** Run clippy and the area tests. Commit.

### Task 4: Job lock, one shared pure core and its model

**Files:**
- Modify: `src/hook_run/job_lock.rs`
- Create: `src/hook_run/job_lock/model.rs`, `docs/design/state-job-lock.md`
- Test: `src/hook_run/job_lock.rs` (`mod tests`)

**Interfaces:**
- Produces: `enum Taken { Busy, Replaced, Held }`, `enum Settled { Run, StopBusy, StopReplaced, StopFinished }`, both `Copy`.
- Produces: `fn settle(taken: Taken, checkpoint_exists: Option<bool>) -> Settled` (pure). `None` means the caller named no checkpoint.
- Consumes: `take`, `note_busy`, `run_locked`, `take_unfinished`, `remove_if_finished` keep their signatures.

- [ ] **Step 1: Confirm the baseline** with `cargo nextest run -E 'test(/job_lock/)'`. Expected: PASS.
- [ ] **Step 2: Refactor.** `run_locked` and `take_unfinished` both run the same sequence: take the lock, log busy, check that the checkpoint exists, release, and remove a finished lock. Move the decision of that sequence into `settle`, and have both functions call it. Run the baseline. Commit as a refactor.
- [ ] **Step 3: Write the model.** The state holds the lock file (present or removed), its holder, the checkpoint (present or removed), and the attempt count, for two jobs. The actions are `Take(job)`, `Finish(job)`, `RemoveCheckpoint`, `Prune`, and `Resume(job)`.
- [ ] **Step 4: Write the properties:** `two_jobs_never_run_on_one_checkpoint`, `a_stopped_job_never_loses_its_attempt_count` (`attempts` never goes below the floor), `a_finished_checkpoint_leaves_no_lock_file`.
- [ ] **Step 5: Check the hypothesis** that `take` returns `None` when the lock file was replaced (the inode check), and that `run_locked` then logs "another job is running" and gives back an attempt although no job is running. If the model confirms it, add `a_replaced_lock_file_is_not_reported_as_busy`, and fix it in its own commit with a changelog entry, or file an issue.
- [ ] **Step 6: Write the conformance tests.** Proptest `real_job_lock_matches_the_model` uses temp files, and `Resume` goes through `give_back_resume_attempt`. The process test `two_jobs_never_run_on_one_checkpoint_across_processes` in `mod tests` starts two child processes with `std::env::current_exe()` and an environment variable that names the child role, on one lock file, and asserts that exactly one runs the job. It is a unit test for the same reason as in Task 3.
- [ ] **Step 7: Write `docs/design/state-job-lock.md`.** The existing tests `only_a_holder_past_the_deadline_is_called_hung` and `a_job_stops_when_its_checkpoint_is_gone` pin the hung holder and the gone checkpoint, so the mapping table names them. Run clippy and the area tests. Commit.

### Task 5: CI and the final gate

**Files:**
- Modify: `.github/workflows/mutants.yml` (only if it does not run the tests of a `#[cfg(test)]` module)

- [ ] **Step 1: Check that the model tests run in the existing `cargo nextest` job.** Run `cargo nextest run --workspace --profile ci -E 'test(/model/)'`. Expected: the three model tests run and PASS under the time caps.
- [ ] **Step 2: Check that `mutants.yml` covers the model and conformance tests.** Run `cargo mutants --list --file src/util/bounded_lock.rs` and confirm that mutants of `next_step` appear. Change the workflow only if they do not. If it changes, run `actionlint` and `zizmor`.
- [ ] **Step 3: Run the repo gate** (`scripts/verify.sh` if present, otherwise `prek run --all-files`) with a 600000 ms timeout.
- [ ] **Step 4: Write the changelog entries** for any bug fix from Tasks 3 and 4, with the `keepachangelog` skill. Check `website/docs/` for the behavior. File an issue for each finding that is not fixed.
- [ ] **Step 5: Write the plan for area 3 and the plan for area 4**, each as a new file under `docs/superpowers/plans/`.
