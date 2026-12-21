# Design: minimax-code gap report

Status: approved 2026-12-21.

## Intent

The user wants to run MiniMax Code (`mcode`) as an alternative to Claude Code, under llmenv, with their real configuration.
"Parity" means that the user's bundles, hooks, skills, plugins, and MCP servers work under `mcode` as they work under Claude Code.
The deliverable is a gap report that says what blocks that, and who must fix each gap.

The Bunny coordinator in `mcode` is a bonus topic, not the goal.

## Goals

1. List every gap between the llmenv Claude Code adapter and what `mcode` supports.
2. Test the gaps against the user's real configuration, not only against the llmenv feature list.
3. Give each gap one owner: llmenv (adapter work), `mcode` (upstream request), or none (the user can live without it).
4. File an epic issue, with one child issue for each gap that llmenv owns.

## Non-goals

- Build the `mcode` adapter. The report feeds a later plan.
- Compare model quality between MiniMax models and Claude models.
- Port the Bunny coordinator into llmenv.

## Anti-goals

- A report that cites the wrong version. A finding that names `v0.8.5` behavior as 0.9.1 behavior is a defect.
- A checklist copied from `docs/reference/crush-gap-report.md`. That report is from 2026-10-17 and predates the v3.14 and v3.15 hook work.

## Constraints

### Versions

- The installed binary is `mcode` 0.9.1 (npm `@minimax-ai/code`, released 2026-12-21), at `~/.minimax-code/releases/0.9.1`.
- No public source exists for 0.9.1.
  The public repo `MiniMax-AI/minimax-code` is a reviewed copy of a private repo (`docs/source-sync.md`).
  Its newest source sync is commit `bafeb38`, tag `v0.8.5`.
  Releases 0.8.6, 0.8.7, 0.8.8, 0.8.9, 0.9.0, and 0.9.1 have no public source.
- The only commit hash in the package, `41acda0c…` in `embedded/mcode-tools/manifest.json`, belongs to `mcode-tools` 0.0.8 and is not in the public repo.
- The shipped JavaScript is minified and has no source maps, so it cannot stand in for source.

### Method

- Source: the code-explorer cache clone of `minimax-code`, pinned to `v0.8.5`.
- Delta: the 0.8.6 to 0.9.1 entries in the shipped `CHANGELOG.md`.
- Run checks: the installed 0.9.1 binary, with a private `MINIMAX_DATA_DIR` so the checks do not touch the user's real `mcode` data.
- Each finding carries one mark: **run-verified (0.9.1)**, **source-verified (v0.8.5)**, or **changelog-only**.
- llmenv: `release/3.x`. llmenv citations name a file and an identifier, not a line.

## Approaches

1. **Adapter checklist plus the user's configuration (chosen).**
   Walk the `AgentAdapter` trait and the Claude Code adapter modules, then materialize the user's real bundles for `mcode` and record what breaks.
   This finds both the generic gaps and the gaps that matter to this user.
2. **Adapter checklist only.**
   Cheaper, but it misses features the user depends on that sit outside the trait, such as the plugin marketplaces and the Agent tool subagent types.
3. **Run the user's daily workflow on `mcode` and log the failures.**
   This finds real pain fast, but it gives no complete list and no citations.

## Design

### Part 1: adapter checklist

The baseline is the code, not the docs:

- The `AgentAdapter` trait in `src/adapter/mod.rs`: instructions file, `materialize`, env vars, plugins, LSP, model providers, output styles, `native_maps`, `supported_hook_events`, `emit_hook_context`, and `config_schema`.
- The modules in `src/adapter/claude_code/`: guard hooks, hook events, hook JSON, the hooks sidecar, settings permissions, managed settings, skill copy, the LSP plugin, commands, and seed.
- The hook event table in `website/docs/engines.md` ("Which hooks each engine supports").

For each item, record what `mcode` has, with a `file:line` citation or a run check.

Known starting points from the `v0.8.5` source:

- `mcode` has hooks with a Claude-compatible adapter and a Codex adapter (`docs/hooks.md`).
- `mcode` has MCP, Skills, plugins (MiniMax format, `docs/plugins/package-format-v1.md`), subagents, Plan Mode, permission modes, `mcode exec` (headless), and ACP.
- `mcode` reads `AGENTS.md` (`mcode init`).
- `MINIMAX_DATA_DIR` sets the data directory. This is the likely counterpart of `CLAUDE_CONFIG_DIR`.

### Part 2: the user's configuration as the test

Materialize the user's real bundles for `mcode` (`base`, `coordinator`, `rust-dev`, and the others in `~/.config/llmenv/bundles`).
List each part that has no `mcode` counterpart.
Check at least these Claude Code features, because the user's workflow depends on them:

- The Agent tool and its subagent types, including `fork`.
- Plugin marketplaces (superpowers, nbl-dev, nbl-diag) and their skills, agents, and hooks.
- Auto mode and its permission rules.
- Output styles.
- The status line.
- Scheduled wake-ups and cron.
- `AskUserQuestion`.

### Part 3: rank each gap

Give each gap one of three owners:

- **llmenv:** the adapter can map it.
- **mcode:** only an `mcode` change can close it. This becomes an upstream request.
- **none:** the user can work without it.

Order the gaps by how much each one blocks daily use.

### Part 4: Bunny (bonus)

One section, at most one page.
Describe the Bunny parts that matter (work items, working state across compaction, cron wake-ups, helper agents, the verdict gate; started with `mcode --bunny`).
For each part, say if it can stand in for a missing Claude Code feature from Part 2.
Note where it overlaps the user's `coordinator` bundle and the llmenv task tracker.

### Output

- The report: `docs/reference/minimax-code-gap-report.md`, in the shape of `docs/reference/opencode-v2-parity.md` (sources block, summary, findings with marks).
- Issues: one epic, with one child issue for each gap that llmenv owns.
  Each issue goes through `create-issue.sh` with a milestone and labels.
- Upstream gaps go in the report only.
  Nothing is filed on `MiniMax-AI/minimax-code` without the user's approval.

## Left to the builder

- The order of the findings inside each section.
- The exact form of each run check.
- How to group the child issues if two gaps share one fix.
