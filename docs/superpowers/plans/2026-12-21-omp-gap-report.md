# omp Gap Report Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task, inline in the current session. The user's global rules forbid superpowers:subagent-driven-development, so this plan does not offer it. Run the plan as a `dev-sprint` that hands off to `nbl-dev:ship-issue`, and read the five steps in `docs/rules/executing-plans.md` (my-llmenv repo) first. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Write `docs/reference/omp-gap-report.md`, which says what blocks the user from running `omp` 19.8.6 instead of Claude Code under llmenv, which third-party plugins close which gaps, and file one issue for each gap that llmenv owns.

**Architecture:** A research deliverable with the same shape as the minimax-code report (`docs/superpowers/plans/2026-12-21-minimax-code-gap-report.md`).
Evidence comes from the `v19.8.6` source in the code-explorer cache and from run checks on an installed `omp` 19.8.6 in an isolated profile.
A per-gap plugin search (Task 4) adds a fourth owner, "plugin", to the gap ranking.

**Tech Stack:** Markdown; TypeScript for the probe extension; `omp` 19.8.6; Homebrew; the nbl-diag `repo-cache.sh` wrapper; `gh`; the npm registry search API.

**Spec:** `docs/superpowers/specs/2026-12-21-omp-gap-report-design.md`

## Global Constraints

- Source: `/Users/ranger/.cache/nbl-diag/repos/oh-my-pi`, pinned to tag `v19.8.6` (commit `d2bc257862`). Read it only by path or through `repo-cache.sh git oh-my-pi ...`. Never edit it or run its scripts.
- `$SCRIPTS` = `/Users/ranger/.cache/llmenv/marketplaces/dev-commons/claude-plugins/nbl-diag/scripts`.
- Install: the user installed `omp` at `~/.local/bin/omp` on 2026-12-21, and `omp --version` prints `omp/19.8.6`. Do not reinstall or upgrade it.
- Isolation: every run check uses `omp --profile llmenv-gap`. Never run `omp` without `--profile`. `PI_CONFIG_DIR` is a directory name under the home dir, not a path, so it is not the isolation tool.
- Model: the user's local provider, `http://localhost:8000/v1`, OpenAI-compatible, model `Qwen4-35B-A3B-oQ4e-splash`. The key is the inline `apiKey` under `custom_provider.local` in `~/.minimax/config.yaml`. Read that file only. Never print, log, or commit the key.
- Marks: **run-verified (19.8.6)** or **source-verified (v19.8.6)**. Citation form: `oh-my-pi/<path>:<line> (v19.8.6)`.
- Owners: llmenv, omp, plugin (named), none.
- Never file an issue or comment on `can1357/oh-my-pi` or on a plugin repo.
- Never install a plugin outside the `llmenv-gap` profile.
- Branch: `docs/omp-gap-report`, from `release/3.x`. The checkout is shared, and there is no worktree, so start only after the minimax-code work on `docs/minimax-code-gap-report` is committed and that branch is no longer checked out by a running agent.
- Report style: one sentence per line; ASD-STE100; `<!-- markdownlint-disable MD013 -->` at the top. Docs-only, so no `CHANGELOG.md` entry.

## Review Focus

1. **Hooks are JS/TS extensions, not shell commands** (`oh-my-pi/docs/hooks.md`, `docs/extensions.md`). Every llmenv hook is a shell command (`llmenv hook-run ...`). Task 2 must answer whether `omp` runs the command hooks in a Claude-format plugin's `hooks.json`. If not, the llmenv fix is a bridge extension, and the report must say so.
2. **The rendered `CLAUDE.md` is invisible to omp.** `omp` never reads `~/.claude/CLAUDE.md` (`docs/context-files.md:287`). Task 3 checks that the llmenv rules reach the model through `~/.omp/agent/AGENTS.md` in the profile, by a run check that asks the model to quote one rule.
3. **A `pi` extension is not an `omp` extension.** A plugin candidate that names only `pi` support must pass a load run check on omp before the report recommends it.
4. **Supply-chain risk in plugin candidates.** A candidate with install scripts, one maintainer, or no release in 90 days is listed with that risk, not recommended without comment.
5. **The local model can fail a check that omp would pass.** When a check depends on what the model chooses (for example, calling a subagent), a failure must be repeated with an explicit instruction before it counts as an omp gap.

---

### Task 1: Install, isolate, and probe

**Files:**
- Create: `.tmp/omp-probe/probe.ts` (not committed)
- Create: `docs/reference/omp-gap-report.md` (skeleton)

**Interfaces:**
- Produces: `.tmp/omp-probe/events/<event>-<n>.json`, one file per event, holding the event object that the extension receives. Tasks 2 and 3 read these.
- Produces: the report skeleton with headings `Sources`, `1. Summary`, `2. Adapter checklist`, `3. The user's configuration`, `4. Plugin search`, `5. Gaps by owner`, `6. Comparison with mcode`, `7. Issues`.

- [ ] **Step 1: Branch and epic**

`git switch -c docs/omp-gap-report release/3.x`.
Read `docs/rules/issue-tracking.md` (my-llmenv repo), then file the epic with `bundles/base/skills/dev-sprint/scripts/create-issue.sh`, title `oh-my-pi (omp) engine: gap report vs Claude Code`. Record the number as `$EPIC`.

- [ ] **Step 2: Check the version**

Run `omp --version`.
Expected: `omp/19.8.6`. If it differs, stop and ask the user, because the source pin no longer matches.

- [ ] **Step 3: Create the profile and add the local model**

Create the `llmenv-gap` profile, and add the local provider by the steps in `oh-my-pi/docs/models.md` or `docs/providers.md` (v19.8.6), section on custom OpenAI-compatible providers.
Record the profile's directory path for the report.
Expected: `omp --profile llmenv-gap -p "Reply with OK."` (or the one-shot form in `docs/cli-reference.md`) prints `OK`.

- [ ] **Step 4: Write the probe extension**

`probe.ts` registers a `pi.on(...)` handler for every event that `oh-my-pi/docs/extensions.md` lists, and writes each event object as JSON to `.tmp/omp-probe/events/`.
Load it with `--extension .tmp/omp-probe/probe.ts`.

- [ ] **Step 5: Run a tool turn, a subagent turn, and a compaction**

Same three runs as the minimax-code plan, Task 1 Step 5, in `.tmp/omp-probe/ws`.
Expected: event files for session start, prompt submit, tool call before and after, and turn end. List the events that never fired.

- [ ] **Step 6: Skeleton, Sources block, commit**

Include the spec and plan files in this commit.

```bash
git add docs/reference/omp-gap-report.md docs/superpowers/specs/2026-12-21-omp-gap-report-design.md docs/superpowers/plans/2026-12-21-omp-gap-report.md
git commit -m "docs: start omp gap report"
```

### Task 2: Adapter checklist (section 2)

**Files:** Modify `docs/reference/omp-gap-report.md`, section 2.

**Interfaces:**
- Consumes: Task 1 event files.
- Produces: the same table columns as the minimax-code report section 2 (`Item`, `Claude Code (llmenv)`, `omp 19.8.6`, `Mark`, `Citation`), so Task 6 can join the two reports row by row.

- [ ] **Step 1: `AgentAdapter` rows and Claude Code module rows**

The row list is the minimax-code plan, Task 2 Steps 1 and 2. The config dir row records whether `--profile` gives a per-environment directory that llmenv can point at.

- [ ] **Step 2: Hook events table**

One row per event in the `website/docs/engines.md` table. Columns: `omp event`, `fires`, `payload fields that differ`, `can block or rewrite`.

- [ ] **Step 3: Command hooks from a Claude-format plugin**

Build a minimal Claude-format plugin in `.tmp/omp-probe/claude-plugin/` with a `hooks/hooks.json` that registers a shell command for `PreToolUse` and `SessionStart`, add it as a local marketplace in the profile, install it, and run one tool turn.
Expected: record whether the command ran, its stdin, and whether a deny result blocked the tool. This row decides Review Focus item 1.

- [ ] **Step 4: Commit**

```bash
git add docs/reference/omp-gap-report.md
git commit -m "docs: add omp adapter checklist to gap report"
```

### Task 3: The user's configuration (section 3)

**Files:** Modify `docs/reference/omp-gap-report.md`, section 3.

**Interfaces:**
- Consumes: `$CLAUDE_CONFIG_DIR` (`settings.json`, `.claude.json`, `skills/`, `plugins/`).
- Produces: the same table columns as the minimax-code report section 3.

- [ ] **Step 1: Inventory**

Same as the minimax-code plan, Task 3 Step 1. If that report is merged, reuse its inventory and note the commit it came from.

- [ ] **Step 2: Real marketplaces**

In the profile, `/marketplace add` the superpowers marketplace and the dev-commons marketplace (sources from `$CLAUDE_CONFIG_DIR/plugins/known_marketplaces.json`). Install `superpowers` and `nbl-dev`.
Expected: for each, record which skills, agents, commands, hooks, and MCP servers load, and the exact error for each part that does not.

- [ ] **Step 3: llmenv rules reach the model**

Copy the rendered `$CLAUDE_CONFIG_DIR/CLAUDE.md` to the profile's `agent/AGENTS.md`. Ask the model to quote the first rule under "Working Relationship".
Expected: the quote matches. Record the size of the file and any truncation.

- [ ] **Step 4: Claude Code features from the spec**

One row each, with a run check where possible: the Agent tool and subagent types, auto mode, output styles, status line, scheduled wake-ups, `AskUserQuestion`, and two MCP servers from `.claude.json` (one stdio, one HTTP).

- [ ] **Step 5: Commit**

```bash
git add docs/reference/omp-gap-report.md
git commit -m "docs: test the user's config against omp in gap report"
```

### Task 4: Plugin search (section 4)

**Files:** Modify `docs/reference/omp-gap-report.md`, section 4.

**Interfaces:**
- Consumes: every row from Tasks 2 and 3 where `omp 19.8.6` is not "same" and omp has no built-in feature for it.
- Produces: one subsection per gap with a candidate table, columns `Plugin`, `Source`, `Names omp support`, `Loads on 19.8.6`, `Closes gap`, `Trust`. Task 5 reads the `Closes gap` column.

- [ ] **Step 1: Search three channels per gap**

npm: `https://registry.npmjs.org/-/v1/search?text=keywords:omp-plugin+<term>` and the same with `keywords:pi-package`.
GitHub: `gh search repos "<term>" --topic oh-my-pi` and `--topic pi-extension`.
Curated: `hashgraph-online/awesome-ai-plugins`.
Keep at most three candidates per gap. For auto mode, include `czottmann/pi-automode`.

- [ ] **Step 2: Trust check per candidate**

From the repo and the npm metadata: repo age, maintainer count, last release date, `preinstall`/`install`/`postinstall` scripts, and the omp permissions or capabilities it requests.

- [ ] **Step 3: Load check for the best candidate per gap**

Install it in the `llmenv-gap` profile only, and run one turn that uses it.
Expected: `Loads on 19.8.6` and `Closes gap` filled with yes or no and the evidence.

- [ ] **Step 4: Commit**

```bash
git add docs/reference/omp-gap-report.md
git commit -m "docs: add omp plugin search to gap report"
```

### Task 5: Gaps by owner and summary (sections 1 and 5)

**Files:** Modify `docs/reference/omp-gap-report.md`, sections 1 and 5.

- [ ] **Step 1: Owner lists**

Four lists: llmenv, omp, plugin (with the plugin name), none. A gap with two owners appears in both lists with a note. Order each list by how much it blocks daily use.

- [ ] **Step 2: Summary**

At most six numbered points. Point 1 answers: can the user run omp as the daily engine today, and what is the largest blocker.

- [ ] **Step 3: Commit**

```bash
git add docs/reference/omp-gap-report.md
git commit -m "docs: rank omp gaps in gap report"
```

### Task 6: Comparison, issues, review, PR (sections 6 and 7)

**Files:** Modify `docs/reference/omp-gap-report.md`, sections 6 and 7; `docs/reference/README.md` if it indexes the other reports.

- [ ] **Step 1: Comparison with mcode**

If `docs/reference/minimax-code-gap-report.md` is on `release/3.x`, add a table joined on the `Item` column: `Item`, `mcode 0.9.1`, `omp 19.8.6`. If it is not merged yet, write "Waits on the minimax-code report" and link its PR.

- [ ] **Step 2: Child issues**

One per item in the llmenv list, through `create-issue.sh`, linked to `$EPIC`. Section 7 lists them. The count equals the llmenv list length.

- [ ] **Step 3: Lint and review**

`npx --no-install markdownlint-cli2 docs/reference/omp-gap-report.md` gives `0 issues`. Then `nbl-dev:review-code` until no finding above Nit remains.

- [ ] **Step 4: Commit, PR, CI, merge**

PR to `release/3.x`, title of 70 characters or fewer, linking `$EPIC`. Watch CI, then merge by the user's merge policy.
