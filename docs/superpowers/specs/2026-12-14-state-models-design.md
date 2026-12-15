# Executable state models for llmenv

Status: approved by the owner on 2026-12-14.
Base branch: `release/3.x`. Milestone: `v3.17.0`.

## Intent

llmenv has state that is hard to change safely.
The state sits in locks, job attempts, task sessions, and the agent notice spool.
Recent bugs share three causes: logic that two modules each carry a copy of, error states that no code handles, and corner cases that appear after a fix.
Examples are #3635, #4339, #3909, #3922, #3923, and #3632.
The owner wants each state area written down as a model that a tool checks, so a change to the state starts from a stated rule and not from a reading of the code.

## Goals

1. Each state area has one model with named states, named actions, and stated properties.
2. A model checker runs each model in CI, over every order of the actions in a small bounded model.
3. The code is bound to the model, so drift fails a test (see Enforcement).
4. Each area has a mapping document that names the Rust function behind each model action.
5. A model finds a duplicate, a missing error state, or a corner case. Each such finding is fixed, or filed as an issue with a number.

## Non-goals

- Checking the behavior of the operating system, such as `flock`. A thin integration test covers that.
- A model of all 63 files under `src/task/` in one step.
- A change of behavior, other than a fix for a bug that a model finds. A refactor that keeps the behavior is in scope (see Refactor).
- A proof of liveness beyond the bound of the model.

## Anti-goals

- A model that nobody updates. It reads as current and is wrong.
- A model that copies the code and checks no property.
- A CI job that adds a long wait to every pull request.

## Constraints

- The checker is stateright. The owner chose it over TLA+ and TLC, because the models stay in Rust and run under `cargo`.
- The newest stateright release is 0.31.0, from 2025-07-27. It is a dev-dependency only, pinned to an exact version.
- Before the install: audit the crate and its dependency tree, and run `cargo deny check`.
- A change to `Cargo.lock` needs `scripts/gen-attribution.sh` and a commit of the two generated attribution files.
- The Rust budget caps apply: 350 executable lines per module and 15 public functions per module.
- The integration tests are one binary, `tests/it`. A model that calls code which is not public lives beside that code as a `#[cfg(test)]` module.
- A model, a mapping document, and a test change are not user-facing. A bug fix that a model finds is user-facing, and needs a changelog entry under `[Unreleased]`.

## Approaches

Three ways to bind the code to a model were considered.

- **A. Replay checker traces against the real code.**
  This gives the strongest link, but it needs a function that maps the real state to the model state, and a harness that runs each action.
- **B. A Rust reference model, checked against the code with proptest.**
  This costs the least. The model and the code are two copies, so a mapping document and a review keep them equal.
- **C. stateright where the model calls the real code.**
  Drift is not possible when the production logic is a pure function from state and action to the next state, and the model calls that function.
  A cross-process file lock cannot be modeled that way until the code splits into a pure core and a thin I/O shell.

The owner chose stateright, with enforcement, and no spike.
Where an area has a pure core, the model calls the core (approach C).
Where it has none, the model is a copy and a proptest conformance test binds it, with one model function per action and one name for each (approach B).

## Enforcement

1. The model calls the production transition function where one exists.
2. Where none exists, a proptest state-machine test runs the same random action sequences on the model and on the code, and compares the results.
3. The mapping document lists each model action, its Rust function, and its test.
4. `mutants.yml` runs on the conformance tests, so a test that cannot fail shows up as a surviving mutant.

## Refactor

The goal is better code, not only a checked copy of the code.
Each area may split into a pure core and a thin I/O shell, so the model calls the real core.
The split is its own commit, before the model, and it keeps the behavior.
The split also removes logic that two modules duplicate, such as the shared bounded lock (#3635) and the shared breaker fixes (#4339).
The existing tests of the area must pass before and after the split.

## Order of areas

1. `src/util/bounded_lock.rs` (105 lines). The smallest area, which sets the pattern.
2. `src/task/store_lock.rs`, then `src/hook_run/job_lock.rs` and `src/hook_run/job_lock/attempts.rs`.
3. Task session ownership: #3923, #3922, and #2902.
4. The agent notice spool: #3632.

## Decided by the owner

- The checker is stateright.
- No spike first.
- Enforcement is in scope, not only documentation.
- The work goes on `release/3.x` in milestone `v3.17.0`.
- A refactor into a pure core is in scope for each area.

## My calls, for the owner to check

- A model lives beside its code as a `#[cfg(test)]` module, so it can call non-public functions.
- A mapping document lives at `docs/design/state-<area>.md`.
- The areas run in the order above.
- Each area is one new issue. The existing issues (#3635, #4339, #3909, #3922, #3923, #3632, #2902) stay open and are linked from the area issue as related work.
- A conformance test for a lock uses threads in one process, with a separate open `File` for each actor, because each open file description contends for `flock` on its own.
  One integration test per lock in `tests/it` uses real child processes, to cover the operating system part.
- The model checks run in the existing `cargo nextest` job. No new CI job is added.
  The builder checks whether `mutants.yml` already runs the tests of a `#[cfg(test)]` module.
- The dependency audit and `cargo deny check` for stateright are the first task.
  If the check fails, the builder stops and asks the owner before any fallback.
- The builder finds the source files of areas 3 and 4 when it plans each area.

## Left to the builder

- The state abstraction and the bounds of each model.
- The list of properties for each area, found by reading the code.
- A time cap for each model check in CI, recorded in the mapping document.
- How a harness drives the real code for each action.
- Whether an area needs a refactor into a pure core before its model can call the code.
