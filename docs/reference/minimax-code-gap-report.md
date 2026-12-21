<!-- markdownlint-disable MD013 -->

# minimax-code (mcode) vs the Claude Code engine: gap report

Sources:

- Installed binary: `mcode` 0.9.1 (npm `@minimax-ai/code`, released 2026-12-21), at `~/.minimax-code/releases/0.9.1`.
- Source: the public `MiniMax-AI/minimax-code` repo, tag `v0.8.5`, commit `bafeb38`.
  This is the newest public source sync.
  Releases 0.8.6 to 0.9.1 have no public source, and the shipped JavaScript is minified with no source maps.
  Every `minimax-code/<path>:<line>` citation below is at `v0.8.5`.
- Delta: the `0.8.6` to `0.9.1` sections of the `CHANGELOG.md` and the `README.md` shipped in the 0.9.1 package.
- Run checks: the 0.9.1 binary with a private data dir (`MINIMAX_DATA_DIR=<llmenv>/.tmp/mcode-data`), so the checks did not touch the user's `~/.minimax`.
  The model was a local Qwen4 35B model behind a custom OpenAI-compatible provider, not a MiniMax model.
  Behavior that depends on the model, such as which tool the model chose, is a property of that model, not of `mcode`.
  A probe plugin in Claude Code format recorded the stdin of every hook call, and a second one tested blocking, matchers, timeouts, and the hook environment.
  A citation of `.tmp/mcode-probe/...` names a run artifact in the gitignored `.tmp/` of the checkout that ran the checks; it is not committed.
- llmenv: `release/3.x` at `8da973ef`.
  llmenv citations name a file and an identifier, not a line, because line numbers differ between release lines.

Issue: [#4560](https://github.com/phaedrus1992/llmenv/issues/4560) (epic).

Each finding carries one of three marks:

- **run-verified (0.9.1)**: reproduced with the installed 0.9.1 binary.
- **source-verified (v0.8.5)**: read in the `v0.8.5` source, not reproduced, and not changed by any 0.8.6 to 0.9.1 changelog entry.
- **changelog-only**: stated in the 0.9.1 `CHANGELOG.md` or `README.md`, with no source and no run check.

## 1. Summary

1. **The user cannot run `mcode` as the daily engine today.**
   llmenv has no `mcode` adapter, so nothing renders the bundles, hooks, skills, or MCP servers into a `MINIMAX_DATA_DIR`.
   The largest blocker after that is the hooks: guards on most tools would be silently off, and slow hooks would be killed (items 2 to 5 of the [llmenv list](#llmenv)).
   Until the adapter writes `permission.json`, none of the user's 76 deny rules and none of the auto-mode rule text apply in `mcode` (llmenv item 9).
2. **Much of the Claude Code shape already works (run-verified (0.9.1)).**
   It loads a Claude Code plugin dir as is (skills, agents, hooks, MCP), sends Claude-shaped hook payloads to a Claude-format plugin, blocks a tool on hook exit 2 even inside a `run_code` script, injects `SessionStart` `additionalContext`, reads a project `CLAUDE.md`, and takes the `.claude.json` `mcpServers` shape in `mcp.json`.
3. **Three hook limits break the user's guards (run-verified (0.9.1)).**
   Only `Bash`, `Read`, `Write`, `Edit`, and `Agent` can get Claude names, so a `WebFetch` or `Grep` matcher never fires.
   Even those five get the Claude name only when the input has no extra key: a `bash` call with a `description` arrived as `bash`, every `Bash` guard was skipped, and the command ran.
   A handler may wait 10 s at most, and `hook-run session_start` took 59 s here.
   A guard that times out fails open: a `Bash|bash` guard killed at its 3 s timeout did not block, and the command ran.
   A hook gets an allowlisted environment, with no `CLAUDE_CONFIG_DIR` and no `LLMENV_*` variable.
4. **Five llmenv events do not exist in `mcode`, and `SessionEnd` did not fire** (`Notification`, `PostToolUseFailure`, `PostToolBatch`, `PermissionDenied`, `PostModelSwitch`).
5. **The user's instructions do not fit.**
   The global `AGENTS.md` is capped at 32 KiB, and a larger file is dropped whole, not cut (run-verified (0.9.1)); the user's `CLAUDE.md` plus `rules/` is about 130 KB.
6. **Plugins load only from a local copy.**
   The public build has no marketplaces, and plugin `commands/` are not read (run-verified (0.9.1)).

These run checks used a local Qwen4 model; the hook, plugin, and config findings do not depend on the model.

Before a first session by hand, set `dataContribution.enabled: false` in `config.yaml`.
A fresh `config.yaml` has it set to `true`.
The 0.9.1 `README.md` calls it "Session evaluation data", separate from usage telemetry and "enabled by default" (changelog-only, `README.md:61-62`); it does not say what the data holds, and this report did not trace it.
The run checks for this report ran with it on.
The README lists other uploads that the offline switch stops: client and Runtime metrics, automatic failure reports (including model request failures), evaluation trajectory uploads, and update checks; it does not say whether `dataContribution` covers any of them.
Only `offline: true` in `config.yaml`, or `MCODE_OFFLINE=1`, `MCODE_DISABLE_TELEMETRY=1`, or `DO_NOT_TRACK=1`, stops those (changelog-only, `README.md:43-47` and `CHANGELOG.md` 0.8.8).

## 2. Adapter checklist

The baseline is the `AgentAdapter` trait in `src/adapter/mod.rs` and the Claude Code adapter in `src/adapter/claude_code/`.
A row whose `mcode 0.9.1` cell is not "same" feeds section 4.

### 2.1 The `AgentAdapter` trait

| Item | Claude Code (llmenv) | mcode 0.9.1 | Mark | Citation |
| --- | --- | --- | --- | --- |
| Config dir env var (`env_vars`) | `CLAUDE_CONFIG_DIR` points at the hashed cache dir. | `MINIMAX_DATA_DIR` moves the whole data dir: config, plugins, skills, hooks, MCP, sessions, and auth. `--profile <name>` selects `~/.minimax-<name>`. The value must be an absolute path; a relative path fails with `Plan document dataDir must be absolute`. One dir holds both config and state, so a hashed cache dir would also hold the session database and the login. | run-verified (0.9.1) | `mcode --help`; run in `.tmp/mcode-data` |
| Activity signal (`is_active`) | `CLAUDE_CONFIG_DIR` is set. | A hook process does not see `MINIMAX_DATA_DIR` (see the environment row in 2.2), so `llmenv hook-run` cannot detect `mcode` from the environment. The engine must come from `--engine`. | run-verified (0.9.1) | env dump of a hook process, `.tmp/mcode-probe/guard` |
| Binary (`binary_name`) | `claude` | `mcode` (also `mcode-tools`). | run-verified (0.9.1) | `~/.minimax-code/bin/mcode` |
| Instructions file | `CLAUDE.md` in the config dir, plus `rules/*.md`. | Global: `$MINIMAX_DATA_DIR/AGENTS.md`, capped at 32 KiB; a larger file is dropped whole, with no warning to the model (a 50 KB file loaded nothing). Project: `CLAUDE.md` first, then `AGENTS.md`; the first non-empty one wins. No `rules/` dir. `--append-system-prompt-file` exists as a launch flag. | run-verified (0.9.1) for both files and the cap (`.tmp/mcode-probe/runs/10-agents-oversize.out`); source-verified (v0.8.5) for the order | `minimax-code/packages/local-runtime-v2/src/service/turn-system/agent-host/preparation/static-prompt-reader.ts:11,13,122,187,301-310` (v0.8.5) |
| `materialize` outputs | `settings.json`, `CLAUDE.md`, `rules/`, `skills/`, `agents/`, `output-styles/`, `hooks/`, plugin state. | Targets: `config.yaml`, `AGENTS.md`, `hooks.json`, `mcp.json`, `permission.json`, `skills/`, `plugins/<name>/`. No adapter exists, so none is written. | run-verified (0.9.1) for `AGENTS.md`, `mcp.json`, `skills/`, `plugins/`; source-verified (v0.8.5) for `hooks.json` and `permission.json` | `minimax-code/packages/local-runtime-v2/src/service/hook-config/hook-config-files.ts:12`, `.../permission/rules/rules.ts:359` (v0.8.5) |
| `supports_plugins` | `true`; marketplaces through `extraKnownMarketplaces` and `enabledPlugins`. | A Claude Code plugin dir (`.claude-plugin/plugin.json`) copied into `$MINIMAX_DATA_DIR/plugins/<name>/` loads as `<name>@local` and is enabled at once: skills, agents, hooks, and MCP servers. Added marketplaces are off in the public build: `mcode plugin marketplace list` prints `Plugin marketplaces are not available in this build.` | run-verified (0.9.1) | `mcode plugin list --json`; `README.md:902-904` (0.9.1 package) |
| `supports_lsp` | `true` (LSP plugin). | No LSP client in the source. | source-verified (v0.8.5) | no match for `lsp` or `languageServer` under `minimax-code/packages` (v0.8.5) |
| `supports_model_providers` | `false` | Yes: `custom_provider` in `config.yaml`, `mcode provider add`, and a models.dev picker. These run checks used one. | run-verified (0.9.1) | `.tmp/mcode-data/config.yaml` |
| `supports_output_styles` | `true` (`outputStyle` key). | No output-style concept. `--system-prompt-file` and `--append-system-prompt-file` are the nearest launch flags. | source-verified (v0.8.5) | no match for `outputStyle` under `minimax-code/packages` (v0.8.5); `mcode --help` |
| `native_maps` | permissions, hooks, plugins, MCP, native. | No adapter, so no map. | n/a | `src/adapter/claude_code/mod.rs` `native_maps` |
| `supported_hook_events` | 15 events (`CLAUDE_CODE_HOOK_EVENTS`). | 11 events: `SessionStart`, `SessionEnd`, `UserPromptSubmit`, `PreToolUse`, `PermissionRequest`, `PostToolUse`, `SubagentStart`, `SubagentStop`, `Stop`, `PreCompact`, `PostCompact`. Any other event name is dropped with `HOOK_EVENT_UNSUPPORTED`. See 2.3. | source-verified (v0.8.5), and the fired subset run-verified (0.9.1) | `minimax-code/packages/agent-modules/plugin-hooks/src/contracts.ts:2-14`, `.../parser.ts:54-57` (v0.8.5) |
| `emit_hook_context` | `hookSpecificOutput.additionalContext`. | Same shape. A `SessionStart` `additionalContext` reached the model. | run-verified (0.9.1) | `.tmp/mcode-probe/runs/4-guard.out` |
| `config_schema` | Typed schema of `settings.json`. | No adapter. `mcode` ships `schemas/` for its plugin format only. | n/a | `minimax-code/schemas/plugins/` (v0.8.5) |

### 2.2 The Claude Code adapter modules

| Item | Claude Code (llmenv) | mcode 0.9.1 | Mark | Citation |
| --- | --- | --- | --- | --- |
| Where hooks live | `settings.json` `hooks`. | Two places. `$MINIMAX_DATA_DIR/hooks.json` is read in the MiniMax format only: native tool names (`bash`, `read`) and native payload fields, and it runs only when its top-level `enabled` is `true`. A Claude-format plugin's `hooks/hooks.json` gets the Claude-compatible adapter: Claude field names and Claude names for five tools. | run-verified (0.9.1) for the plugin path; source-verified (v0.8.5) for `hooks.json` | `minimax-code/packages/local-runtime-v2/src/service/hook-config/hook-config-document.ts:104,362`, `.../plugin-system/plugin/package/compatibility-reader.ts:47-53` (v0.8.5) |
| `hook_json`: handler shape | `type: command`, no timeout set, so Claude Code's default applies. | Only synchronous `type: command` handlers run. A `timeout` must be an integer from 1 to 10 seconds; the default is 5 seconds. A handler with `timeout: 30` or `timeout: 600` was dropped and never ran. At most 64 handlers per plugin. All handlers of one event share a 15 s budget (3 s for `SessionEnd`) and run 8 at a time; a handler that starts after the budget is gone is skipped. A handler that times out, is skipped, or fails to run fails open: `mcode` logs `Plugin hook command failed open` and the tool runs. A guard that slept past its 3 s timeout and then exited 2 did not block the `bash` call. Two size limits also fail open: when the stdin JSON is over 1 MiB (for example a `write` of a large file), no handler runs; when a handler writes more than 64 KiB to stdout or stderr, its result is dropped. | run-verified (0.9.1) for the timeout drop and the fail-open on timeout (`.tmp/mcode-probe/runs/9-failopen.out`); source-verified (v0.8.5) for the rest | `minimax-code/packages/agent-modules/plugin-hooks/src/parser.ts:12-14,203,427-433`, `.../runner.ts:36,41-42,132-150,259-262,289,1629-1645,2164`, `.../command-executor.ts:4,84` (v0.8.5) |
| `hook_events`: matchers | Claude tool names, anchored regex such as `^(Bash\|Edit)$`. | Anchored regex works (`^(Read\|Bash)$` fired). Only `bash`, `read`, `write`, `edit`, and `task` can get Claude names (`Bash`, `Read`, `Write`, `Edit`, `Agent`), and only when the input has the exact Claude-compatible shape. A `bash` input with any key other than `command`, `timeout_ms`, and `run_in_background` keeps the name `bash`: a call with a `description` key arrived as `bash`, and the `Bash` and `^(Read\|Bash)$` guards did not run. `grep`, `glob`, `web_fetch`, `web_search`, `skill`, `todowrite`, and `run_code` always keep native names: a `Grep\|Glob\|WebFetch` matcher never fired, and `grep\|glob\|web_fetch` did. | run-verified (0.9.1) for `bash`, `read`, `grep`, `glob`, and `run_code`; source-verified (v0.8.5) for `web_fetch`, `web_search`, `skill`, and `todowrite` | `minimax-code/packages/agent-modules/plugin-hooks/src/wire-tool-adapter.ts:21-34,240-278` (v0.8.5); `.tmp/mcode-probe/runs/4-guard.out`, `.tmp/mcode-probe/runs/8-failopen.out` |
| `guard_hooks`: blocking | `PreToolUse` exit 2 or `permissionDecision: deny` blocks the tool. | Same. Exit 2 blocked a `bash` call inside `run_code`; the model got the stderr text and `PTC_TOOL_BLOCKED`. `updatedInput`, `decision: block`, `continue: false`, and `stopReason` are parsed. | run-verified (0.9.1) for exit 2; source-verified (v0.8.5) for the JSON fields | `minimax-code/packages/agent-modules/plugin-hooks/src/runner.ts:303,593-645,698-734` (v0.8.5) |
| Hook environment | The hook inherits the session environment. | The hook gets an allowlist only: `PATH`, `HOME`, `LANG`, `TERM`, `SHELL`, `USER`, `TMPDIR`, `TEMP`, `TMP` (plus Windows names), and the plugin vars `CLAUDE_PLUGIN_ROOT`, `MINIMAX_PLUGIN_ROOT`, `CODEX_PLUGIN_ROOT`, `PLUGIN_ROOT`, `CLAUDE_PLUGIN_DATA`, `PLUGIN_DATA`, `CLAUDE_PROJECT_DIR`, `MINIMAX_PROJECT_DIR`, `CODEX_PROJECT_DIR`, and `CLAUDE_EFFORT` (when the turn has an effort level). No `CLAUDE_CONFIG_DIR`, no `MINIMAX_DATA_DIR`, and no `LLMENV_*` var reaches the hook. | run-verified (0.9.1) | `minimax-code/packages/agent-modules/plugin-hooks/src/runner.ts:386-402,1712-1738` (v0.8.5); env dump in `.tmp/mcode-probe/guard` |
| `hooks_sidecar` | Tells owned hooks from foreign ones in `settings.json`. | Each local plugin is one direct child dir of `$MINIMAX_DATA_DIR/plugins/`. A design note, not a finding: if llmenv writes its hooks into its own plugin dir there (llmenv item 3), it owns the whole dir and needs no sidecar to tell its hooks from foreign ones. | n/a (design note) | `minimax-code/docs/examples.md:234` (v0.8.5) |
| `settings_permissions` | `permissions.allow/ask/deny`, `defaultMode`. | Rules live in `$MINIMAX_DATA_DIR/permission.json` (codec v1 and v2). Modes are `default`, `acceptEdits`, `bypassPermissions`, `auto`, and `off`; `auto` is the default. Its classifier runs only in the MiniMax cloud gateway, and only with a MiniMax login; with no login (as in these run checks) `auto` asks instead. With a login, each classified call sends the tool input, the workspace root, and recent conversation messages to that gateway, even when the model is local. The rule syntax was not compared with Claude Code rule strings. | source-verified (v0.8.5) for the file, the modes, and the classifier; run-verified (0.9.1) that `auto` is the default (status line shows `Auto`) | `minimax-code/packages/config/src/config.ts:269-274`, `.../permission/rules/rules.ts:359`, `.../permission/initialize.ts:110-126`, `.../permission/decision/facade.ts:840-875` (v0.8.5) |
| `settings_managed` | Rules for llmenv-owned paths. | No counterpart. | source-verified (v0.8.5) | — |
| `skill_copy` | Skills copied into the config dir. | Skills load from `$MINIMAX_DATA_DIR/skills/`, from the workspace `.minimax/skills/`, `.claude/skills/`, and `.agents/skills/`, and from the user roots `~/.claude/skills/`, `~/.codex/skills/`, and `~/.agents/skills/`. The user roots are outside `MINIMAX_DATA_DIR` and on by default: the user's `~/.agents/skills/llmenv` loaded in the private data dir. `skills.external.sources.<id>.enabled: false` in `config.yaml` turns one root off; `skills.external.enabled: false` turns off every external root, the workspace roots included. | run-verified (0.9.1) for `$MINIMAX_DATA_DIR/skills/`, workspace `.claude/skills/` and `.agents/skills/`, and `~/.agents/skills/`; source-verified (v0.8.5) for the other roots and the switch | `.tmp/mcode-probe/runs/6-context.out`; `minimax-code/packages/local-runtime/src/skills/roots.ts:85-120`, `.../config/src/skills-config.ts:27-29,51,73-83` (v0.8.5) |
| `lsp_plugin` | Writes the LSP plugin. | No LSP. | source-verified (v0.8.5) | — |
| `commands` | `llmenv hook-run --engine claude_code <event>` and the guards. | `llmenv hook-run` accepts an `mcode` payload under the `mcode` environment allowlist and exits 0. With the memory server down, `session_start` took 59 s, `pre_tool_use` 0.9 s, and `user_prompt_submit` 0.05 s. | run-verified (0.9.1) | `.tmp/mcode-probe/hookrun-check.sh` |
| `seed`: `statusLine` | `llmenv statusline` reads Claude Code's status JSON on stdin. | `tui.customStatusLine.command` in `config.yaml`, gated by `tui.statusLine` naming `custom-command`. Stdin is a small snake_case JSON (`session_id`, workspace, model, and the trigger event); timeout 500 ms to 30 s, default 5 s. | source-verified (v0.8.5) | `minimax-code/packages/tui/src/host/custom-status-command.ts:11-35` (v0.8.5) |
| `.claude.json` MCP servers | `mcpServers` in `.claude.json`. | `$MINIMAX_DATA_DIR/mcp.json` takes the same `mcpServers` shape. The user's stdio `codebase-memory-mcp` entry, copied unchanged, exposed its 17 tools. The HTTP `icm` entry gave no tools, because its host was down during the check. A workspace `.mcp.json` needs a per-profile approval since 0.9.0. | run-verified (0.9.1) for stdio; changelog-only for `.mcp.json` approval | `minimax-code/packages/local-runtime-v2/src/service/mcp/runtime/config-file.ts:8` (v0.8.5); `CHANGELOG.md` 0.9.0 |
| `autoMemoryEnabled` | `false` | `memory.enabled: false` in a fresh `config.yaml`. A fresh `config.yaml` also has `dataContribution.enabled: true`. | run-verified (0.9.1) | `.tmp/mcode-data/config.yaml.orig` |
| `syncClaudeAiSkills` | `false` | No counterpart. `mcode` ships 33 built-in skills in `.builtin-skills/`, managed in `/skills`. | run-verified (0.9.1) | `.tmp/mcode-data/.builtin-skills/` |

### 2.3 Hook events

"Fires" comes from the probe plugin only.
"Stdin fields that differ" compares each recorded payload with what `llmenv hook-run` reads: `hook_event_name`, `session_id`, `tool_name`, `tool_input`, `tool_response`, `tool_use_id`, `cwd`, `agent_id`, and `source`.

| Event | Fires on mcode | Stdin fields that differ from Claude Code | Output fields honored |
| --- | --- | --- | --- |
| `SessionStart` | yes, once per `exec` (`source: startup`); not after a manual `/compact`, and not on `--continue` before the first prompt | adds `prompt_id`, `model`; `transcript_path` is a Claude-shaped JSONL projection under `$TMPDIR/minimax-plugin-hooks/transcripts/` | `additionalContext` (run-verified); `continue` is discarded |
| `SessionEnd` | no: not at the end of `mcode exec`, and not on TUI exit | — | none for the Claude format |
| `UserPromptSubmit` | yes | adds `prompt_id`, `permission_mode` | `additionalContext`, `decision: block` (source-verified) |
| `PreToolUse` | yes, for each tool; with PTC on (the default) it fires for `run_code` and again for each tool that the script calls | `tool_name` is native for all but five tools (2.2); in a subagent, `session_id` is the child session and `agent_id`/`agent_type` are added | exit 2, `permissionDecision`, `updatedInput` |
| `PermissionRequest` | not seen (auto mode raised no prompt) | — | `permissionDecision` (source-verified) |
| `PostToolUse` | yes, but not for `run_code` itself and not for a blocked tool | adds `duration_ms`; `tool_response` has Claude shapes for `Read` and `Bash` | `additionalContext` (source-verified) |
| `SubagentStart` | yes | `agent_id` is the child session id (`mvs_…`); `agent_type` is the role (`explore`) | `continue` is discarded |
| `SubagentStop` | yes | adds `agent_transcript_path`, `last_assistant_message` | source-verified only |
| `Stop` | yes | adds `last_assistant_message`, `effort` | `decision: block` (source-verified) |
| `PreCompact` | yes, on manual `/compact` | `trigger: manual`, `custom_instructions: ""` | `systemMessage` discarded |
| `PostCompact` | yes | `compact_summary` holds the summary text | `systemMessage` discarded |
| `Notification`, `PostToolUseFailure`, `PostToolBatch`, `PermissionDenied`, `PostModelSwitch` | no: not in the event list | — | — |

`PostCompact` is not in `CLAUDE_CODE_HOOK_EVENTS`, so llmenv registers nothing for it today.

### 2.4 Source rows against the 0.8.6 to 0.9.1 delta

Each source-verified row above was checked against the 0.8.6 to 0.9.1 changelog for its feature name.
No entry changes the hook event list, the handler timeout, the hook environment, the instruction files, the output style, the status line, or LSP.
Four entries touch rows above:

- 0.9.0 "hardened side-chat confirmation and Hook rewrite guards": this may touch hook rewrites (`updatedInput`); its effect is unknown. The row keeps its mark.
- 0.9.0 "Workspace `.mcp.json` servers now require per-profile local approval": the MCP row cites it.
- 0.8.6 "Fixed stdio MCP Servers inheriting local model API keys, cloud credentials and CI tokens": a stdio MCP server that needs such a variable must get it from its `env` block.
- 0.8.6 "In `auto` permission mode, reading public HTTP(S) addresses no longer raises an approval card every time": this changes the rule path of `auto` before the classifier, not the cloud-only classifier. The auto rows keep their marks.

## 3. The user's configuration

### 3.1 Inventory

The rendered Claude Code config of the environment that wrote this report holds:

- 48 hook handlers on 15 events in `settings.json`: 23 are `llmenv` commands (`hook-run`, `tmp-guard`, `config-guard`, `config-context`), and 25 are bundle scripts under `hooks/` (38 scripts on disk), such as `identity-guard.sh`, `bash-command-guard.sh`, `main-guard.sh`, `vault-guard.sh`, and the four `*-budget.sh` checks.
  No handler sets a `timeout`.
- 6 of those handlers are on events that `mcode` does not have: `Notification`, `PermissionDenied`, `PostModelSwitch`, `PostToolBatch` (two, one of them `clippy-batch.sh`), and `PostToolUseFailure`.
- 5 bundle hook scripts read a Claude Code or llmenv environment variable: `identity-guard.sh`, `stealth-mode-check.sh`, `claude-home-check.sh`, `vault-provider.sh`, and `test-hooks.sh`.
- Permissions: `defaultMode: auto`, 403 allow, 19 ask, and 76 deny rules.
- `outputStyle: ben`, `statusLine` = `llmenv statusline --color always`, `autoMemoryEnabled: false`, `syncClaudeAiSkills: false`.
- 10 enabled plugins from three marketplaces: `superpowers`, `code-review`, `code-simplifier`, `commit-commands`, `feature-dev`, `pr-review-toolkit` (claude-plugins-official), `nbl-dev`, `nbl-qa`, `ai-native-repo` (applied-ai), and `nbl-diag` (dev-commons).
  Together they have 42 skills, 32 agents, 9 `commands/` files, and one `hooks/hooks.json` (superpowers).
- 19 llmenv-rendered skills in `skills/`.
- `CLAUDE.md` of 20 KB, plus 29 files in `rules/` (110 KB).
- MCP servers in `.claude.json`: `codebase-memory-mcp` (stdio) and `icm` (HTTP).

### 3.2 Features

| Feature | Used by | mcode 0.9.1 | Mark | Citation |
| --- | --- | --- | --- | --- |
| Claude Code plugin load | all 10 plugins | `superpowers` (15 skills), `nbl-dev` (12 skills, 19 agents), and `pr-review-toolkit` (5 agents) loaded from a copied plugin dir. Plugin skills are scoped as `superpowers:brainstorming`, and plugin agents as `nbl-dev:rust-reviewer`. | run-verified (0.9.1) | `mcode plugin list --json`; `.tmp/mcode-probe/runs/6-context.out` |
| Plugin `SessionStart` hook | superpowers | The superpowers `SessionStart` hook ran and its `additionalContext` reached the model. | run-verified (0.9.1) | `.tmp/mcode-probe/runs/7-superpowers.out` |
| Plugin `commands/` | code-review, commit-commands, feature-dev, pr-review-toolkit, nbl-dev, nbl-diag | Not loaded. `pr-review-toolkit` has `commands/review-pr.md` and loaded 0 skills. The compatible reader reads skills, MCP, hooks, and agents only. | run-verified (0.9.1) | `minimax-code/packages/local-runtime-v2/src/service/plugin-system/plugin/package/compatibility-reader.ts:43-61` (v0.8.5) |
| Plugin agent that does not parse (`silent-failure-hunter`) | pr-review-toolkit | `silent-failure-hunter` did not load (5 of 6 agents). The reader skips an agent it cannot parse with `AGENT_INVALID` and shows no error in `mcode plugin list`. The exact cause was not isolated. | run-verified (0.9.1) | `minimax-code/packages/local-runtime-v2/src/service/plugin-system/plugin/package/agent/compatible.ts:160` (v0.8.5) |
| Plugin marketplaces | superpowers, nbl-dev, nbl-diag | Not available in the public build. A plugin must be copied into `$MINIMAX_DATA_DIR/plugins/` by hand, one dir per plugin, and kept up to date by hand. | run-verified (0.9.1) | `mcode plugin marketplace list` |
| Agent tool and subagent types | Agent tool, `fork`, plugin agents | The `task` tool, shown to Claude-format hooks as `Agent` with `subagent_type`. Roles: `explore`, `worker`, `verifier`, any custom agent, and `<plugin>:<agent>`. No `fork` type. Background tasks use `task_output`, `task_append`, `task_stop`. | run-verified (0.9.1) for the call and the role list; source-verified (v0.8.5) for no `fork` | `minimax-code/packages/agent-tools/src/desktop/builtin-defs.ts:255-400` (v0.8.5) |
| Subagent hook identity | `llmenv hook-run` per-session state | A tool call in a subagent carries the child's `session_id`, plus `agent_id` and `agent_type`. Only the parent's `SubagentStart` links the child id to the parent `session_id`. | run-verified (0.9.1) | `.tmp/mcode-probe/runs/2-subagent/` |
| Programmatic tool calling | every `PreToolUse` guard | PTC is on by default: the model wraps tool calls in one `run_code` script. Guards still fire for each inner call, and a block reaches the model. `run_code` itself gets a `PreToolUse` but no `PostToolUse`. | run-verified (0.9.1) | `.tmp/mcode-probe/runs/1-tools/` |
| Guard matchers on native tool names | `identity-guard.sh` (`WebFetch`, `WebSearch`, `Skill`, `TaskCreate`, `AskUserQuestion`, …), `github-fetch-guard.sh` (`WebFetch`), the `^(TaskCreate\|TaskList\|TaskUpdate)$` `hook-run` entry, and every `Bash` guard (`bash-command-guard.sh`, `main-guard.sh`, `vault-guard.sh`, `tmp-guard`, …) | A Claude-name matcher for a tool outside the five mapped ones never fires. A `Bash` matcher does not fire for a `bash` call whose input has an extra key such as `description`; such a call ran with no `Bash` guard. These guards are silently off. | run-verified (0.9.1) | `.tmp/mcode-probe/guard` hits; `.tmp/mcode-probe/runs/8-failopen.out` |
| Hook timeout | every handler | 10 s at most, 5 s by default, and a guard that times out fails open. `llmenv hook-run session_start` took 59 s with the memory server down, so it would be killed. | run-verified (0.9.1) | `.tmp/mcode-probe/hookrun-check.sh`; `.tmp/mcode-probe/runs/9-failopen.out` |
| Hook environment | the 5 scripts above, `llmenv config-guard` | No `CLAUDE_CONFIG_DIR` or `LLMENV_*` reaches a hook. `config-guard` finds the config dir from `CLAUDE_CONFIG_DIR` (`src/cli/config_guard.rs`). | run-verified (0.9.1) | env dump in `.tmp/mcode-probe/guard` |
| Auto mode and its rules | `defaultMode: auto`, `autoMode` rules | `auto` exists and is the default. Its classifier is the MiniMax cloud gateway, used only with a MiniMax login; with a custom provider and no login, `auto` asks. With a login, classification sends the tool input and recent messages to MiniMax. The Claude Code `autoMode` rule text has no counterpart key. | run-verified (0.9.1) for the mode; source-verified (v0.8.5) for the classifier | `minimax-code/packages/config/src/permission-config.ts:31-36`, `.../local-runtime-v2/src/service/permission/decision/facade.ts:840-875` (v0.8.5) |
| Output styles | `outputStyle: ben` | None. | source-verified (v0.8.5) | 2.1 |
| Status line | `llmenv statusline` | `tui.customStatusLine.command`, with a different stdin payload. | source-verified (v0.8.5) | 2.2 |
| Scheduled wake-ups and cron | `ScheduleWakeup`, `CronCreate` | `cron_create`, `cron_read`, `cron_update`, `cron_delete`, and `self_reminder` exist only while the `mavis` capability is on; they were not in the tool list of a default `exec` session. Background `task` and `bash` jobs wake the session when they finish. | run-verified (0.9.1) that they are absent by default; source-verified (v0.8.5) for the gate | `minimax-code/packages/agent-tools/src/cron/tool-defs.ts:7-24` (v0.8.5) |
| `AskUserQuestion` | skills that ask the user | `ask_user` exists. It was not in the tool list of `mcode exec`, which has no user to ask. | run-verified (0.9.1) for `exec`; source-verified (v0.8.5) for the tool | `minimax-code/packages/agent-tools/src/ask-user/defs.ts:117` (v0.8.5) |
| MCP servers | `codebase-memory-mcp`, `icm` | `codebase-memory-mcp` worked from `mcp.json`. `icm` was not reachable during the check, so its HTTP config is not proven. | run-verified (0.9.1) | 2.2 |
| Global instructions | `CLAUDE.md` + `rules/` (130 KB) | `$MINIMAX_DATA_DIR/AGENTS.md` loads up to 32 KiB, a quarter of the user's text; a larger file loads nothing at all. | run-verified (0.9.1) | 2.1 |
| Skills outside llmenv scope | the scope rules of llmenv | `~/.agents/skills/` (and, per the source, `~/.claude/skills/` and `~/.codex/skills/`) loads in every session by default, whatever `MINIMAX_DATA_DIR` is. The user's `~/.agents/skills/llmenv` loaded in the private data dir. `skills.external.sources.<id>.enabled: false` turns one of these roots off. | run-verified (0.9.1) for `~/.agents/skills/`; source-verified (v0.8.5) for the rest | `.tmp/mcode-probe/runs/6-context.out`; 2.2 `skill_copy` |

## 4. Gaps by owner

Owners: **llmenv** (the adapter can map it), **mcode** (only an upstream change closes it), and **none** (the user can work without it).
A gap with two owners is in both lists, with a note.
Each list starts with the gap that blocks daily use most.

### llmenv

1. **No `mcode` adapter.** Nothing renders the user's bundles into a `MINIMAX_DATA_DIR`: no `AGENTS.md`, `mcp.json`, `skills/`, or hook plugin. `MINIMAX_DATA_DIR` holds the login and the session database as well as config, so the hashed cache dir cannot simply become the data dir. The global `AGENTS.md` cap of 32 KiB means `CLAUDE.md` plus `rules/` (about 130 KB) must be cut down, or loaded some other way; a file over the cap is dropped whole, so the adapter must check the size and fail loudly. A fresh `config.yaml` has `dataContribution.enabled: true`, so the rendered `config.yaml` must set it to `false`; what that setting sends to the vendor was not checked. Also an `mcode` owner gap (the cap). ([2.1](#21-the-agentadapter-trait), [2.2](#22-the-claude-code-adapter-modules))
2. **Guards are silently off when the tool name is native.** That is every tool outside the five mapped names, and any of the five whose input has an extra key (a `bash` call with a `description`). The adapter must match both names for every guarded tool (`^(Bash|bash)$`, `WebFetch|web_fetch`, `Grep|grep`, and so on), and `hook-run` and the guard scripts must accept both forms of `tool_name` and of `tool_input` (`file_path` or `path`, `timeout` or `timeout_ms`). Also an `mcode` owner gap (more names in the Claude adapter). ([2.2](#22-the-claude-code-adapter-modules), [3.2](#32-features))
3. **Hooks need a home.** The adapter must write its hooks as an llmenv-owned Claude-format plugin in `$MINIMAX_DATA_DIR/plugins/`, because the user `hooks.json` gets native payloads. It must drop the five events that `mcode` lacks, with a warning, and set an explicit `timeout` of 10 or less on each handler. ([2.2](#22-the-claude-code-adapter-modules), [2.3](#23-hook-events))
4. **`hook-run session_start` can exceed the 10 s cap.** It took 59 s with the memory server down. Slow work must move out of the blocking path, or the hook is killed and its context is lost. The same limit applies to every guard: a `PreToolUse` guard that is killed, or that starts after the 15 s event budget is gone, fails open and the tool runs. A hook must also keep its stdout and stderr under 64 KiB, or its result is dropped. Also an `mcode` owner gap (the cap). ([2.2](#22-the-claude-code-adapter-modules))
5. **Hook commands that need an environment variable get none.** The adapter must put each value that a hook needs (the config dir, the engine) on the command line, because `mcode` passes an allowlist only. `config-guard` and five bundle scripts read such a variable today. Also an `mcode` owner gap (no pass-through option). ([2.2](#22-the-claude-code-adapter-modules), [3.2](#32-features))
6. **Plugins must be copied, and their commands converted.** With no marketplace in the public build, the adapter must copy each enabled plugin into `$MINIMAX_DATA_DIR/plugins/<name>/` and keep it current. `commands/` files are not read, so the adapter must render them as skills. Also an `mcode` owner gap. ([3.2](#32-features))
7. **Subagent tool calls carry the child `session_id`.** `hook-run` must link a child id to its parent through `SubagentStart`, or per-session state splits across child sessions. ([3.2](#32-features))
8. **MCP servers and skills.** Render `mcp.json` from the MCP capabilities, and copy skills into `$MINIMAX_DATA_DIR/skills/`. Both formats already match. Write `skills.external.sources.user-cc.enabled: false`, and the same for `user-codex` and `user-agents`, in the rendered `config.yaml`, so skills outside llmenv scope do not load. The master switch `skills.external.enabled: false` also drops the workspace roots (`.claude/skills/`, `.agents/skills/`, `.minimax/skills/`), so use it only if project skills should not load either. Also an `mcode` owner gap (the user roots are on by default). ([2.2](#22-the-claude-code-adapter-modules), [3.2](#32-features))
9. **Permissions and mode.** Translate the allow, ask, and deny rules into `permission.json`, and set the permission mode. Until then no deny rule applies. The rule syntax needs a check against `rule-codec.ts`, so it is not known yet which deny rules `mcode` can express. The Claude Code `autoMode` rule text has no counterpart key; the adapter must report that it is dropped, or carry it in the instructions. ([2.2](#22-the-claude-code-adapter-modules))
10. **Status line and output style.** Map `llmenv statusline` to `tui.customStatusLine.command` with its stdin payload, and render the output style through the existing skill fallback. ([2.2](#22-the-claude-code-adapter-modules), [3.2](#32-features))

### mcode

1. **Hook timeout capped at 10 s, default 5 s, with a 15 s budget per event, and a failed guard fails open.** A handler with a larger `timeout` is dropped with a `HOOK_SCHEMA_INVALID` diagnostic (`parser.ts:233-237`, v0.8.5) that neither `mcode plugin list` nor `mcode exec` showed (run-verified (0.9.1)); the TUI `/plugins` panel was not checked. A guard that times out, is skipped, or fails to run lets the tool run, with only a log line. So does a hook input over 1 MiB, which no adapter change can avoid, and a hook output over 64 KiB. Also an llmenv owner gap (item 4). ([2.2](#22-the-claude-code-adapter-modules))
2. **Hook environment is an allowlist with no pass-through.** Also an llmenv owner gap (item 5). ([2.2](#22-the-claude-code-adapter-modules))
3. **Only five tools can have Claude names in the Claude-compatible adapter, and only for an input with no extra key.** Also an llmenv owner gap (item 2). ([2.2](#22-the-claude-code-adapter-modules))
4. **Global `AGENTS.md` capped at 32 KiB and dropped whole when larger, with no warning; no `rules/` dir.** Also an llmenv owner gap (item 1). ([2.1](#21-the-agentadapter-trait))
5. **No plugin marketplaces in the public build, and `commands/` not read.** Also an llmenv owner gap (item 6). ([3.2](#32-features))
6. **Five events missing:** `Notification`, `PostToolUseFailure`, `PostToolBatch`, `PermissionDenied`, `PostModelSwitch`. ([2.3](#23-hook-events))
7. **`SessionEnd` did not fire** at the end of `mcode exec` or on TUI exit, and no `SessionStart` fired after a manual `/compact`. llmenv session-end work, such as the session log flush, does not run. ([2.3](#23-hook-events))
8. **User skill roots outside `MINIMAX_DATA_DIR` are on by default** (`~/.claude/skills/`, `~/.codex/skills/`, `~/.agents/skills/`). A config switch turns them off. Also an llmenv owner gap (item 8). ([2.2](#22-the-claude-code-adapter-modules), [3.2](#32-features))
9. **No `PostToolUse` for `run_code` or for a blocked tool.** ([2.3](#23-hook-events))
10. **A plugin agent that does not parse is skipped with no visible error.** ([3.2](#32-features))
11. **No output styles, no LSP, and no `fork` subagent type.** The user can work without these. ([2.1](#21-the-agentadapter-trait), [3.2](#32-features))

### none

1. **`AskUserQuestion`:** `ask_user` exists in the interactive TUI. ([3.2](#32-features))
2. **Scheduled wake-ups:** background `task` and `bash` jobs wake the session; cron needs the `mavis` capability (Bunny). ([3.2](#32-features))
3. **Auto mode itself:** `auto` exists and is the default. Without a MiniMax login it asks instead of classifying; with a login it sends tool input and recent messages to the MiniMax gateway. Its rule text is llmenv item 9. ([3.2](#32-features))

## 5. Bunny

Bunny is a coordinator mode, started with `mcode --bunny`.
It ran with the custom provider: the status line showed `bunny`, `Main`, and `Auto` (run-verified (0.9.1)).
Its parts, from `minimax-code/packages/local-runtime-v2/` (v0.8.5) unless marked:

- **Work items (assignments).** The main conversation dispatches each task as an assignment to its own child session (`assignment_create`, `assignment_send`), then waits for the task to report back (`assets/agents/bunny/system-prompt.md:120-175`). This overlaps the user's `coordinator` bundle, which launches worker sessions from briefs. It does not stand in for a section 3 gap: the Agent tool gap is already closed by `task`.
- **Working state across compaction.** A `working_state` ledger of corrections, constraints, open questions, and context gaps is kept in the database and injected each turn; the compactor writes deltas to it, and closed entries stay visible for 7 days (`src/service/working-state/contracts.ts:5-24`, `compactor-delta.ts`). This overlaps `llmenv task` (durable, file-based progress) and ICM memory. It is in-database, so neither llmenv nor ICM can read it.
- **Cron wake-ups.** `cron_create`, `cron_read`, `cron_update`, `cron_delete`, and `self_reminder` (`packages/agent-tools/src/cron/tool-defs.ts:7-24`). A cron run is a system event, not new user approval (`system-prompt.md:157-158`). This is the only `mcode` counterpart of `ScheduleWakeup` and `CronCreate`, and it needs Bunny or the `mavis` capability.
- **Helper agents.** A `verifier` and other helpers run as background subagents. Since 0.9.1, a `verifier` launched from the main conversation always runs in the background (changelog-only).
- **Verdict gate.** A `<verdict-notice>` makes the coordinator review a result before it reports it (`system-prompt.md:156,357-359`). The `coordinator` bundle has no automatic gate of this kind; its rules ask the coordinator to check results.
- **Restart.** Since 0.8.9, unfinished Bunny tasks resume after a Runtime restart (changelog-only).

Bunny stands in for one section 3 gap only: cron wake-ups.
It does not replace the `coordinator` bundle for this user, because its state lives in the `mcode` database, and the bundle depends on GitHub, herdr, and file-based briefs.

## 6. Issues

Epic: [#4560](https://github.com/phaedrus1992/llmenv/issues/4560).
One child issue for each item of the [llmenv list](#llmenv), all in milestone v4.0.0:

1. [#4562](https://github.com/phaedrus1992/llmenv/issues/4562): render bundles into a `MINIMAX_DATA_DIR` (item 1).
2. [#4563](https://github.com/phaedrus1992/llmenv/issues/4563): map hook matchers to native tool names (item 2).
3. [#4564](https://github.com/phaedrus1992/llmenv/issues/4564): write llmenv hooks as a Claude-format plugin (item 3).
4. [#4565](https://github.com/phaedrus1992/llmenv/issues/4565): `hook-run session_start` within the 10 s cap (item 4).
5. [#4566](https://github.com/phaedrus1992/llmenv/issues/4566): hooks get no `CLAUDE_CONFIG_DIR` or `LLMENV_*` variable (item 5).
6. [#4567](https://github.com/phaedrus1992/llmenv/issues/4567): copy enabled plugins and render commands as skills (item 6).
7. [#4568](https://github.com/phaedrus1992/llmenv/issues/4568): link subagent session ids to the parent session (item 7).
8. [#4569](https://github.com/phaedrus1992/llmenv/issues/4569): render `mcp.json` and copy skills (item 8).
9. [#4570](https://github.com/phaedrus1992/llmenv/issues/4570): translate permission rules to `permission.json` (item 9).
10. [#4571](https://github.com/phaedrus1992/llmenv/issues/4571): status line command and output style (item 10).

The [mcode list](#mcode) stays in this report.
Nothing is filed on `MiniMax-AI/minimax-code`.
