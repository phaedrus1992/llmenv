# Design: oh-my-pi (omp) gap report

Status: approved 2026-12-21, including the install of `omp` at `~/.local/bin/omp`.

## Intent

The user wants to evaluate oh-my-pi (`omp`) as another alternative to Claude Code, under llmenv, with their real configuration.
"Parity" has the same meaning as in the minimax-code report (`docs/superpowers/specs/2026-12-21-minimax-code-gap-report-design.md`): the user's bundles, hooks, skills, plugins, and MCP servers work under `omp` as they work under Claude Code.

`omp` has many built-in features, and it also has a large plugin ecosystem.
So each gap has a third possible fix: a third-party plugin that already exists.
The report must search for such plugins.

## Goals

1. List every gap between the llmenv Claude Code adapter and what `omp` supports.
2. Test the gaps against the user's real configuration.
3. For each gap that `omp` itself does not close, search for a third-party plugin that closes it, and assess the best candidate.
4. Give each gap one owner: llmenv, `omp` upstream, a named plugin, or none.
5. File an epic issue, with one child issue for each gap that llmenv owns.

## Non-goals

- Build the `omp` adapter.
- Compare model quality.
- Survey the whole plugin ecosystem. npm lists 15,731 packages with the `pi-package` keyword and 154 with `omp-plugin` (2026-12-21). The search is per gap only.
- Compare `omp` with upstream `pi`, except where `omp` relies on a `pi` mechanism.

## Anti-goals

- A plugin recommendation without evidence that it loads on `omp` `v19.8.6`. A `pi` extension does not automatically work on `omp`.
- A plugin recommendation that ignores supply-chain risk. Each named plugin gets a short trust check (see Part 3).
- A report that cites the wrong version.

## Constraints

### Versions

- Source: `can1357/oh-my-pi`, in the code-explorer cache, pinned to tag `v19.8.6` (commit `d2bc257862`), the newest tag on 2026-12-21.
- The user installed `omp` at `~/.local/bin/omp` on 2026-12-21. `omp --version` prints `omp/19.8.6`, which matches the source tag.
- Each finding carries one mark: **run-verified (19.8.6)** or **source-verified (v19.8.6)**.
  When the binary matches the tag, there is no changelog-only mark.

### Method

- Run checks use a private config dir, through `PI_CONFIG_DIR` or an `omp` profile (`docs/environment-variables.md`), so they do not touch any real `omp` data.
- The run-check model is the user's local `Qwen4-35B-A3B-oQ4e-splash`, at `http://localhost:8000/v1`, added as a custom OpenAI-compatible provider in the private config dir.
- llmenv: the branch that the report lands on. llmenv citations name a file and an identifier, not a line.

### Known starting points (source-verified, v19.8.6)

- `omp` reads Claude Code plugin marketplaces: `.claude-plugin/marketplace.json` is a fallback catalog path (`docs/marketplace.md`).
- `omp` reads MCP servers from `.claude/` project config (`docs/mcp-config.md:17`, `:37`).
- `omp` reads `.claude/CLAUDE.md` from the current directory only, and never reads `~/.claude/CLAUDE.md`. The user-level file is `~/.omp/agent/AGENTS.md` (`docs/context-files.md:286-287`, `:299`).
- `omp` has hooks (`docs/hooks.md`), extensions (`docs/extensions.md`), an approval mode (`docs/approval-mode.md`), memory (`docs/memory.md`), subagents, LSP, and ACP.

## Approaches

1. **Same method as the minimax-code report, plus a per-gap plugin search (chosen).**
   One method across both reports lets the user compare the two engines directly.
2. **Plugin-first: survey the ecosystem, then map plugins to features.**
   This does not fit, because `omp` has most features built in, and the ecosystem is too large to survey.
3. **Run the user's daily workflow on `omp` and log the failures.**
   Fast, but it gives no complete list and no citations.

## Design

### Part 1: adapter checklist

Same as the minimax-code design, Part 1: each `AgentAdapter` item in `src/adapter/mod.rs`, each module in `src/adapter/claude_code/`, and each event in the `website/docs/engines.md` hook table.
Hook payloads come from a probe hook that records the stdin JSON for each event, as in the minimax-code plan, Task 1.
Reuse the probe script from that plan if it is committed or still in `.tmp/mcode-probe/`.

### Part 2: the user's configuration as the test

Same as the minimax-code design, Part 2, with two additions that `omp` makes testable:

- Add the user's real marketplaces (superpowers, dev-commons) with `/marketplace add`, install one plugin from each, and record what loads: skills, agents, commands, hooks, and MCP servers.
- Check how `omp` treats the llmenv-rendered `CLAUDE.md`, given that `omp` never reads `~/.claude/CLAUDE.md`. The likely counterpart is `~/.omp/agent/AGENTS.md` under the private config dir.

### Part 3: plugin search for each remaining gap

For each gap that Parts 1 and 2 leave open and that `omp` has no built-in feature for:

1. Search three channels:
   - npm, with the keywords `omp-plugin` and `pi-package` plus the feature name.
   - GitHub, with the topics `oh-my-pi` and `pi-extension` plus the feature name.
   - Curated lists, such as `hashgraph-online/awesome-ai-plugins`.
2. Keep at most three candidates for each gap. Prefer a candidate that names `omp` support. An example is `czottmann/pi-automode`, which says that it gives `omp` an auto mode like Claude Code's.
3. For the best candidate, record:
   - Whether it loads on `omp` 19.8.6 (a run check).
   - Whether it closes the gap.
   - A trust check: repo age, maintainer count, last release date, install scripts, and the permissions it asks for.
4. Do not install a candidate outside the private config dir.

### Part 4: rank each gap

Owners: **llmenv** (the adapter can map it), **omp** (only an upstream change closes it), **plugin** (a named third-party plugin closes it), **none** (the user can work without it).
A gap that a plugin closes but llmenv must still wire up gets both owners.
Order the gaps by how much each one blocks daily use.

### Part 5: comparison with mcode

One short table: for each gap row, the `mcode` status from the minimax-code report beside the `omp` status.
This part waits until the minimax-code report is merged.

### Output

- The report: `docs/reference/omp-gap-report.md`, in the shape of `docs/reference/opencode-v2-parity.md`.
- Issues: one epic, with one child issue for each gap that llmenv owns.
- No issue or comment on `can1357/oh-my-pi` or on any plugin repo without the user's approval.

## Left to the builder

- The exact search terms for each gap.
- The order of findings inside each section.
- How to group child issues that share one fix.
