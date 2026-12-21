# minimax-code Gap Report Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task, inline in the current session. The user's global rules forbid superpowers:subagent-driven-development, so this plan does not offer it. Run the plan as a `dev-sprint` that hands off to `nbl-dev:ship-issue`, and read the five steps in `docs/rules/executing-plans.md` (my-llmenv repo) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Write `docs/reference/minimax-code-gap-report.md`, which says what blocks the user from running `mcode` 0.9.1 instead of Claude Code under llmenv, and file one issue for each gap that llmenv owns.

**Architecture:** This is a research deliverable, not product code.
Each task fills one section of one Markdown report, from three evidence sources: the `v0.8.5` source in the code-explorer cache, the 0.8.6–0.9.1 changelog in the installed package, and run checks on the installed 0.9.1 binary.
A run-check harness (Task 1) records the hook payloads that `mcode` sends, so the hook findings rest on observed data.

**Tech Stack:** Markdown; Bash for the probe hook; `mcode` 0.9.1; the nbl-diag `repo-cache.sh` wrapper; `gh` through `create-issue.sh`.

**Spec:** `docs/superpowers/specs/2026-12-21-minimax-code-gap-report-design.md`

## Global Constraints

- Installed binary: `mcode` 0.9.1 at `~/.minimax-code/releases/0.9.1/lib/node_modules/@minimax-ai/code` (call it `$PKG`).
- Source: `/Users/ranger/.cache/nbl-diag/repos/minimax-code`, pinned to tag `v0.8.5` (commit `bafeb38`). Read it only through the paths or `repo-cache.sh git minimax-code ...`. Never edit, commit, or run scripts inside it.
- `$SCRIPTS` = `/Users/ranger/.cache/llmenv/marketplaces/dev-commons/claude-plugins/nbl-diag/scripts`.
- Delta source: `$PKG/CHANGELOG.md`, sections `## 0.8.6` to `## 0.9.1`.
- Every finding carries exactly one mark: **run-verified (0.9.1)**, **source-verified (v0.8.5)**, or **changelog-only**.
- A source citation reads `minimax-code/<path>:<line> (v0.8.5)`. An llmenv citation names a file and an identifier, not a line.
- Run checks use a private data dir: `MINIMAX_DATA_DIR=$PWD/.tmp/mcode-data`. Never touch `~/.minimax`.
- Never file an issue or comment on `MiniMax-AI/minimax-code`. Upstream gaps go in the report only.
- Branch: `docs/minimax-code-gap-report`, from `release/3.x`.
- Report style: one sentence per line; ASD-STE100 prose; `<!-- markdownlint-disable MD013 -->` at the top, as in `docs/reference/opencode-v2-parity.md`.
- The report is docs-only, so it needs no `CHANGELOG.md` entry.

## Review Focus

1. **A model turn needs credentials.** Hooks fire only on a real turn. If `.tmp/mcode-data` has no login and no BYOK provider, every hook check fails, and the plan must stop at Task 1 Step 2 and ask the user for credentials. It must not downgrade those findings to source-verified without saying so.
2. **A feature that 0.8.6–0.9.1 changed.** A source-verified finding can be wrong for 0.9.1. Task 2 Step 4 checks every source-verified row against the changelog delta.
3. **The Claude-compatible hook format may differ in detail.** Same event names can still carry different field names (`tool_name`, `tool_input`, `session_id`, `cwd`, `transcript_path`). The probe hook in Task 1 records the real stdin JSON, and Task 2 compares it field by field with what `llmenv hook-run` reads.
4. **Plugin skills and agents from a Claude Code marketplace.** `mcode` may load a Claude-format plugin, or only its own MiniMax format. Task 3 tests one real Claude Code plugin from the user's set, not a toy plugin.
5. **A gap with two owners.** Some gaps need both an llmenv mapping and an `mcode` change. Task 4 records both owners and files the llmenv half only.

---

### Task 1: Branch, issue, and run-check harness

**Files:**
- Create: `.tmp/mcode-probe/probe-hook.sh` (not committed)
- Create: `.tmp/mcode-probe/plugin/` (a MiniMax-format test plugin, not committed)
- Create: `docs/reference/minimax-code-gap-report.md` (skeleton)

**Interfaces:**
- Produces: `.tmp/mcode-probe/events/<EventName>-<n>.json`, one file for each hook call, holding the exact stdin JSON. Tasks 2 and 3 read these files.
- Produces: the report skeleton with these headings, in order: `Sources`, `1. Summary`, `2. Adapter checklist`, `3. The user's configuration`, `4. Gaps by owner`, `5. Bunny`, `6. Issues`.

- [ ] **Step 1: Create the branch and the tracking issue**

Run `git switch -c docs/minimax-code-gap-report release/3.x`.
Read `docs/rules/issue-tracking.md` (my-llmenv repo), then file the epic through `bundles/base/skills/dev-sprint/scripts/create-issue.sh` with title `minimax-code (mcode) engine: gap report vs Claude Code` and the design doc path in the body.
Expected: the script prints an issue number. Record it as `$EPIC`.

- [ ] **Step 2: Confirm credentials for run checks**

Run `MINIMAX_DATA_DIR=$PWD/.tmp/mcode-data mcode exec --mode lightweight "Reply with OK."`.
Expected: the output contains `OK`.
If it fails with a login or provider error, stop and ask the user to run `! MINIMAX_DATA_DIR=$PWD/.tmp/mcode-data mcode login --region global` or to give a BYOK provider. Do not continue without it.

- [ ] **Step 3: Write the probe hook**

`probe-hook.sh` reads stdin, writes it unchanged to `.tmp/mcode-probe/events/<event>-<epoch-ns>.json`, and exits 0 with no stdout.
The event name comes from the `hook_event_name` field; if that field is absent, the script writes to `unknown-<epoch-ns>.json` (that absence is itself a finding).
Run `shellcheck` and `shfmt -d` on it. Expected: no output.

- [ ] **Step 4: Register the probe for every event**

Build a MiniMax-format plugin in `.tmp/mcode-probe/plugin/` per `minimax-code/docs/plugins/package-format-v1.md (v0.8.5)`, with one hook document that registers `probe-hook.sh` for every event name that `docs/hooks.md` lists, plus `Notification`, `PreCompact`, `SessionEnd`, `PostToolUseFailure`, `PostToolBatch`, `PermissionDenied`, and `PostModelSwitch`.
Install and enable it in the private data dir by the local plugin steps in `minimax-code/docs/examples.md (v0.8.5)`, section "Manage plugins".

- [ ] **Step 5: Run one turn that uses a tool, then a subagent, then a compaction**

Run `mcode exec` in `.tmp/mcode-probe/ws` (a scratch git repo) three times: one prompt that reads a file, one that asks for a subagent, and one `/compact` in the TUI.
Expected: `.tmp/mcode-probe/events/` holds at least `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, and `Stop` files. List the events that never fired.

- [ ] **Step 6: Write the report skeleton and the Sources block, then commit**

Sources block: the three evidence sources from the Global Constraints, the marks, the llmenv branch and commit, and `$EPIC`.

```bash
git add docs/reference/minimax-code-gap-report.md
git commit -m "docs: start minimax-code gap report"
```

### Task 2: Adapter checklist (report section 2)

**Files:**
- Modify: `docs/reference/minimax-code-gap-report.md`, section `2. Adapter checklist`

**Interfaces:**
- Consumes: `.tmp/mcode-probe/events/*.json` from Task 1.
- Produces: one table with columns `Item`, `Claude Code (llmenv)`, `mcode 0.9.1`, `Mark`, `Citation`. Task 4 reads every row whose `mcode 0.9.1` cell is not "same".

- [ ] **Step 1: One row for each `AgentAdapter` item**

Rows, from `src/adapter/mod.rs` `AgentAdapter`: config dir env var, instructions file, `materialize` outputs, `supports_plugins`, `supports_lsp`, `supports_model_providers`, `supports_output_styles`, `native_maps`, `supported_hook_events`, `emit_hook_context`, `config_schema`.
For the config dir row, record whether `MINIMAX_DATA_DIR` or `--profile` gives a per-environment directory, as `CLAUDE_CONFIG_DIR` does.

- [ ] **Step 2: One row for each Claude Code adapter module**

Rows, from `src/adapter/claude_code/`: `guard_hooks`, `hook_events`, `hook_json`, `hooks_sidecar`, `settings_permissions`, `settings_managed`, `skill_copy`, `lsp_plugin`, `commands`, `seed`, plus `.claude.json` MCP servers and the `autoMemoryEnabled` and `syncClaudeAiSkills` settings.

- [ ] **Step 3: Hook events table**

One row for each event in the `website/docs/engines.md` table "Which hooks each engine supports", with columns `fires on mcode`, `stdin fields that differ from Claude Code`, and `output fields honored`.
"Fires" comes from Task 1 events only (run-verified).
For the field diff, compare each event file with the fields that `llmenv hook-run` reads for that event in `src/` (search `hook_event_name`).

- [ ] **Step 4: Check every source-verified row against the delta**

For each row marked source-verified, search `$PKG/CHANGELOG.md` sections 0.8.6–0.9.1 for the feature name.
Expected: each such row either keeps its mark or gets a note naming the changelog entry that changed it.

- [ ] **Step 5: Commit**

```bash
git add docs/reference/minimax-code-gap-report.md
git commit -m "docs: add mcode adapter checklist to gap report"
```

### Task 3: The user's configuration (report section 3)

**Files:**
- Modify: `docs/reference/minimax-code-gap-report.md`, section `3. The user's configuration`

**Interfaces:**
- Consumes: the materialized Claude Code config dir of this environment (`$CLAUDE_CONFIG_DIR`: `settings.json`, `.claude.json`, `skills/`, `plugins/`).
- Produces: one table with columns `Feature`, `Used by` (bundle or plugin), `mcode 0.9.1`, `Mark`, `Citation`.

- [ ] **Step 1: Inventory what the user's environment uses**

From `$CLAUDE_CONFIG_DIR/settings.json`: hook commands for each event, `enabledPlugins`, permission rules, `defaultMode`, output style, status line.
From `.claude.json`: `mcpServers`.
From `skills/` and the enabled plugins: count of skills, agents, and commands.
Expected: a list, with the bundle or plugin that owns each item.

- [ ] **Step 2: Test the Claude Code features named in the spec**

One row each, with a run check where one is possible: the Agent tool and subagent types (`fork` included), plugin marketplaces (superpowers, nbl-dev, nbl-diag), auto mode and its rules, output styles, the status line, scheduled wake-ups and cron, `AskUserQuestion`.

- [ ] **Step 3: Load one real Claude Code plugin**

Copy `superpowers` from the user's plugin cache into the private data dir as a plugin and enable it.
Expected: record whether its skills list, whether its `SessionStart` hook fires (Task 1 probe pattern), and the exact error if it does not load.

- [ ] **Step 4: Point MCP at the user's servers**

Add two servers from `.claude.json` (one stdio, one HTTP) to the private `config.yaml` by the `mcode` MCP format, and run one prompt that lists tools.
Expected: both servers' tools appear, or the error is recorded.

- [ ] **Step 5: Commit**

```bash
git add docs/reference/minimax-code-gap-report.md
git commit -m "docs: test the user's config against mcode in gap report"
```

### Task 4: Gaps by owner, summary, and Bunny (sections 1, 4, 5)

**Files:**
- Modify: `docs/reference/minimax-code-gap-report.md`, sections `1. Summary`, `4. Gaps by owner`, `5. Bunny`

**Interfaces:**
- Consumes: every non-"same" row from Tasks 2 and 3.
- Produces: section 4 as three lists, `llmenv`, `mcode`, `none`, each item one line with a link to its row. Task 5 files one issue for each `llmenv` item.

- [ ] **Step 1: Give each gap one owner**

Owners and their test, from the spec: llmenv (the adapter can map it), mcode (only an upstream change closes it), none (the user can work without it).
A gap with two owners appears in both the llmenv and mcode lists, with a note.
Order each list by how much the gap blocks daily use, most first.

- [ ] **Step 2: Bunny section, one page or less**

Sources: `minimax-code/packages/local-runtime-v2/src/service/bunny/`, `.../service/working-state/`, `.../assets/agents/bunny/system-prompt.md`, `minimax-code/packages/agent-tools/src/cron/tool-defs.ts` (all v0.8.5), and `mcode --bunny` (0.9.1).
For each Bunny part (work items, working state across compaction, cron wake-ups, helper agents, verdict gate), state whether it stands in for a section 3 gap, and where it overlaps the user's `coordinator` bundle or `llmenv task`.

- [ ] **Step 3: Summary**

At most six numbered points. The first point answers: can the user run `mcode` as the daily engine today, and what is the largest blocker.

- [ ] **Step 4: Commit**

```bash
git add docs/reference/minimax-code-gap-report.md
git commit -m "docs: rank mcode gaps and add Bunny notes to gap report"
```

### Task 5: Issues, review, and PR

**Files:**
- Modify: `docs/reference/minimax-code-gap-report.md`, section `6. Issues`
- Modify: `docs/reference/README.md` (add the report to the index, if the index lists the other gap reports)

- [ ] **Step 1: File the child issues**

One issue for each item in the section 4 `llmenv` list, through `create-issue.sh`, each linked to `$EPIC` and to its report row.
Expected: section 6 lists every child issue number. The count equals the `llmenv` list length.

- [ ] **Step 2: Lint**

Run `npx --no-install markdownlint-cli2 docs/reference/minimax-code-gap-report.md`.
Expected: `0 issues`.

- [ ] **Step 3: Review**

Run `nbl-dev:review-code` on the branch.
Expected: every finding above Nit is fixed or filed, and `check-ledger.py` exits 0. Repeat until a run reports none above Nit.

- [ ] **Step 4: Commit, push, PR, CI, merge**

Commit the section 6 and index edits.
Open the PR to `release/3.x` with a title of 70 characters or fewer that links `$EPIC`.
Watch CI with `gh pr checks --watch`, then merge by the merge policy in the user's global rules.
