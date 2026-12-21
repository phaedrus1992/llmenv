<!-- markdownlint-disable MD013 -->

# oh-my-pi (omp) vs the Claude Code engine: gap report

Sources:

- omp source: `can1357/oh-my-pi`, tag `v19.8.6`, commit `d2bc257862`.
  Every `oh-my-pi/<path>:<line>` citation below is at that tag.
- Run checks: the `omp` 19.8.6 binary at `~/.local/bin/omp` (`omp --version` prints `omp/19.8.6`), always with `--profile llmenv-gap`.
  The profile root is `~/.omp/profiles/llmenv-gap/`, and its agent directory is `~/.omp/profiles/llmenv-gap/agent/`.
  The model is the local `Qwen4-35B-A3B-oQ4e-splash` at `http://localhost:8000/v1`, added in the profile `models.yml` as provider `qwenlocal`.
  The scratch workspace is a separate git repository under `.tmp/omp-probe/ws`.
- Probe: an omp extension that registers a handler for each event in `oh-my-pi/docs/extensions.md:658-883 (v19.8.6)` and writes each event object to a file.
  It changes no result.
- Plugin candidates: the npm registry (keywords `omp-plugin` and `pi-package`), GitHub topics `oh-my-pi` and `pi-extension`, and `hashgraph-online/awesome-ai-plugins`, searched on 2026-12-21.
  Candidate sources were read from code-explorer cache clones at the commits named in section 4.
- llmenv: `release/3.x` at `8da973ef`.
  llmenv citations name a file and an identifier, not a line.

Issue: [#4561](https://github.com/phaedrus1992/llmenv/issues/4561) (epic), children #4576 to #4586.
Sibling report: [#4560](https://github.com/phaedrus1992/llmenv/issues/4560) (minimax-code).

Each finding carries one of two marks:

- **run-verified (19.8.6)**: reproduced with the installed binary.
- **source-verified (v19.8.6)**: read in the source or docs at the tag, not reproduced.

The binary and the source tag are the same version, so no finding is changelog-only.

## 1. Summary

1. **The user cannot run omp as the daily engine today.**
   The largest blocker is the hooks.
   Every llmenv hook is a shell command, and omp runs no shell-command hook from `settings.json` or from a Claude-format plugin `hooks/hooks.json` (run-verified, section 2.4).
   With no hooks, none of the 18 `PreToolUse` guards runs, and omp starts in `yolo` approval mode, where every tool runs without a prompt (`oh-my-pi/docs/approval-mode.md:29 (v19.8.6)`).
2. **The fix is an llmenv bridge extension, the same pattern as the opencode `plugin/llmenv.js`.**
   The omp extension API has an event for 11 of the 15 Claude Code hook events, and `tool_call` can block a tool or change its input (run-verified, section 2.3).
   A third-party plugin, `ZeR020/omp-hooks`, already runs Claude-shape command hooks and blocked a tool in a run check, but it has one maintainer, no release since 2026-07-14, and a hard-coded settings path that ignores profiles (section 4.1).
3. **Plugins mostly work.**
   omp installs the user's real Claude Code marketplaces, and the skills, agents, and slash commands of `superpowers`, `nbl-dev`, and `nbl-diag` load (run-verified).
   None of the three ships an MCP server, so plugin MCP loading is source-verified only (`oh-my-pi/packages/coding-agent/src/discovery/claude-plugins.ts:449-673 (v19.8.6)`).
   Only the plugin hooks do not run, which removes the `superpowers` and `nbl-diag` `SessionStart` context.
4. **The llmenv rules reach the main session but not subagents.**
   omp reads the rendered `CLAUDE.md` when it is copied to the profile `agent/AGENTS.md`, with no truncation (run-verified).
   omp does not pass a file named `AGENTS.md` to a subagent, and a subagent in a run check did not have the rules (run-verified).
   The `rules/*.md` files need a frontmatter translation before omp loads them.
5. **Two third-party "auto mode" plugins do not load on 19.8.6** (run-verified).
   `czottmann/pi-automode` imports `@earendil-works/pi-tui`, which omp removed, and `NickF93/omp-automode` imports omp internal paths that do not resolve.
   omp has a built-in judge-model interceptor (`toolInterceptor.rules`), so the auto-mode gap goes to llmenv, not to a plugin.
6. **Isolation is incomplete.**
   A named profile still reads `~/.agents/skills/`, so the 31 entries there, outside llmenv scope, load as skills (run-verified).
   The omp provider id `local` is dropped with no warning (run-verified).

## 2. Adapter checklist

### 2.1 The `AgentAdapter` trait

| Item | Claude Code (llmenv) | omp 19.8.6 | Mark | Citation |
| --- | --- | --- | --- | --- |
| Config dir env var (`env_vars`) | `CLAUDE_CONFIG_DIR` points at the hashed cache dir. | Two options. `OMP_PROFILE=<name>` isolates auth, sessions, settings, plugins, MCP, and caches under `~/.omp/profiles/<name>/`, but the root is fixed under the home dir. `PI_CODING_AGENT_DIR` takes a full path, but only for the default profile, and it moves the agent dir only, not `plugins/` or `marketplaces.json`. A profile is the usable per-environment dir. | run-verified (19.8.6) | `oh-my-pi/packages/utils/src/dirs.ts:138 (v19.8.6)`, `oh-my-pi/docs/environment-variables.md:635-638 (v19.8.6)` |
| Activity signal (`is_active`) | `CLAUDE_CONFIG_DIR` is set. | A `bash` tool child gets `PI_SESSION_ID` and `PI_SESSION_FILE`. A process that a bridge extension starts gets what the bridge sets. | source-verified (v19.8.6) | `oh-my-pi/packages/coding-agent/src/exec/bash-executor.ts:64-77 (v19.8.6)` |
| Binary (`binary_name`) | `claude` | `omp` | run-verified (19.8.6) | — |
| Instructions file | `CLAUDE.md` in the config dir, plus `rules/*.md`. | User level: `<agent dir>/AGENTS.md`. `~/.claude/CLAUDE.md` is never read. User rules: `<agent dir>/rules/*.md` and `RULES.md`. | run-verified (19.8.6) | `oh-my-pi/docs/context-files.md:286-287 (v19.8.6)`, `oh-my-pi/docs/rulebook-matching-pipeline.md:70 (v19.8.6)` |
| `materialize` outputs | `settings.json`, `CLAUDE.md`, `rules/`, `skills/`, `agents/`, `.claude.json`, plugin registry. | Agent dir: `config.yml`, `models.yml`, `mcp.json`, `AGENTS.md`, `RULES.md`, `rules/`, `skills/`, `agents/`. Profile root: `marketplaces.json`, `plugins/installed_plugins.json`. | run-verified (19.8.6) | `oh-my-pi/docs/settings.md:17 (v19.8.6)`, `oh-my-pi/docs/models.md:25-26 (v19.8.6)` |
| `supports_plugins` | `true`; marketplaces through `extraKnownMarketplaces` and `enabledPlugins`. | Yes. `omp plugin marketplace add` reads `.claude-plugin/marketplace.json`; installed plugins load skills, agents, commands, rules, and MCP servers. Plugin `hooks.json` does not run (2.4). | run-verified (19.8.6) | `oh-my-pi/docs/marketplace.md:16-18 (v19.8.6)` |
| `supports_lsp` | `true` (LSP plugin). | Built-in `lsp` tool with its own server config. | source-verified (v19.8.6) | `oh-my-pi/docs/lsp-config.md:7-8 (v19.8.6)` |
| `supports_model_providers` | `false` | Yes: `models.yml` custom providers, `modelRoles` in `config.yml`. A key can come from an env var name or a `!command`. | run-verified (19.8.6) | `oh-my-pi/docs/models.md:67-117 (v19.8.6)`, `oh-my-pi/docs/models.md:604 (v19.8.6)` |
| `supports_output_styles` | `true` (`outputStyle` key). | No output-style concept. `APPEND_SYSTEM.md` in the agent dir appends text to the system prompt. | source-verified (v19.8.6) | `oh-my-pi/docs/system-prompt-customization.md:29 (v19.8.6)` |
| `native_maps` | permissions, hooks, plugins, MCP, native. | No adapter, so no map. | — | `src/adapter/mod.rs` `AgentAdapter::native_maps` |
| `supported_hook_events` | 15 events (`CLAUDE_CODE_HOOK_EVENTS`). | No command-hook events. Through an extension, 11 of the 15 have a counterpart (2.3). | run-verified (19.8.6) | `src/adapter/claude_code/mod.rs` `CLAUDE_CODE_HOOK_EVENTS` |
| `emit_hook_context` | `hookSpecificOutput.additionalContext`. | Extension return values: `tool_call` and `tool_result` return `additionalContext`; `before_agent_start` returns custom messages; `context` replaces messages. | source-verified (v19.8.6) | `oh-my-pi/docs/extensions.md:801-808 (v19.8.6)`, `oh-my-pi/docs/extensions.md:753-757 (v19.8.6)` |
| `config_schema` | Typed schema of `settings.json`. | No adapter. omp ships `mcp-schema.json`. | source-verified (v19.8.6) | `oh-my-pi/docs/mcp-config.md:9 (v19.8.6)` |

### 2.2 The Claude Code adapter modules

| Item | Claude Code (llmenv) | omp 19.8.6 | Mark | Citation |
| --- | --- | --- | --- | --- |
| Where hooks live | `settings.json` `hooks`. | omp hooks are JS/TS extension modules. `--hook` is an alias for `--extension`, and plugin hooks are `hooks/pre/*.ts` and `hooks/post/*.ts` files. | run-verified (19.8.6) | `oh-my-pi/docs/hooks.md:7-12 (v19.8.6)` |
| `hook_json`: handler shape | `type: command`. | No command handler. A handler is `pi.on(event, fn)` in a module. | source-verified (v19.8.6) | `oh-my-pi/docs/extensions.md:17-36 (v19.8.6)` |
| `hook_events`: matchers | Claude tool names, anchored regex. | A handler gets every tool call and filters on `event.toolName`. Tool names are lower case (`read`, `bash`, `task`). | run-verified (19.8.6) | probe `tool_call` files |
| `guard_hooks`: blocking | `PreToolUse` exit 2 or `permissionDecision: deny`. | `tool_call` returns `{ block: true, reason }`, or a revised `input`. | source-verified (v19.8.6) | `oh-my-pi/docs/extensions.md:91-96 (v19.8.6)`, `oh-my-pi/docs/extensions.md:801 (v19.8.6)` |
| Hook environment | The hook inherits the session environment. | An extension runs in the omp process. A command it starts gets the environment it passes. | source-verified (v19.8.6) | `oh-my-pi/docs/extensions.md:74 (v19.8.6)` |
| `hooks_sidecar` | Tells owned hooks from foreign ones. | No counterpart. A bridge extension would own its own config file. | — | `src/adapter/claude_code/hooks_sidecar.rs` |
| `settings_permissions` | `permissions.allow/ask/deny` (403/19/76 rules), `defaultMode: auto`. | `tools.approvalMode` (`always-ask`, `always-ask-cached`, `write`, `yolo`; default `yolo`), `tools.approval.<tool>`, `bash.patterns` (glob with `allow`/`prompt`/`deny`), `tools.restrictedFolders` (always prompt), `toolInterceptor.rules` (regex or judge-model deny). A `Read(~/.ssh/**)` deny has no exact counterpart: `restrictedFolders` prompts and does not deny. | source-verified (v19.8.6) | `oh-my-pi/docs/approval-mode.md:22-29 (v19.8.6)`, `oh-my-pi/docs/approval-mode.md:54 (v19.8.6)`, `oh-my-pi/docs/tools/bash.md:133-135 (v19.8.6)` |
| `settings_managed` | Rules for llmenv-owned paths. | `bash.patterns` `allow` entries could carry them. | source-verified (v19.8.6) | `oh-my-pi/docs/tools/bash.md:137-160 (v19.8.6)` |
| `skill_copy` | Skills copied into the config dir. | `<agent dir>/skills/` loads. `~/.agents/skills/` also loads under a named profile (3.2). | run-verified (19.8.6) | `oh-my-pi/packages/coding-agent/src/discovery/agents.ts:175 (v19.8.6)` |
| `lsp_plugin` | Writes the LSP plugin. | Built-in LSP; config in `lsp.json`. | source-verified (v19.8.6) | `oh-my-pi/docs/lsp-config.md:7-8 (v19.8.6)` |
| `commands` | `llmenv hook-run --engine claude_code <event>` and the guards. | A bridge extension would call `llmenv hook-run --engine omp <event>` with a Claude-shape stdin. | — | `src/adapter/claude_code/commands.rs` |
| `seed`: `statusLine` | `llmenv statusline` reads Claude Code's status JSON on stdin. | `statusLine` has presets and segments, and no command segment. An extension can show text with `ctx.ui.setStatus`. | source-verified (v19.8.6) | `oh-my-pi/docs/settings.md:1032-1078 (v19.8.6)`, `oh-my-pi/docs/extensions.md:1552 (v19.8.6)` |
| `.claude.json` MCP servers | `mcpServers` in `.claude.json`. | `<agent dir>/mcp.json`, same `mcpServers` shape. Both user servers connected (3.2). | run-verified (19.8.6) | `oh-my-pi/docs/mcp-config.md:49 (v19.8.6)` |
| `autoMemoryEnabled` | `false` | `memory.backend: off` by default. | run-verified (19.8.6) | `omp config list` |
| `syncClaudeAiSkills` | `false` | No counterpart; omp bundles its own agents (`task`, `scout`, `reviewer`, `security-reviewer`). | run-verified (19.8.6) | — |

### 2.3 Hook events

Probe runs: a tool turn (run 1), a subagent turn (run 2), and a manual `/compact` through `omp --continue -p /compact` (run 3), all in print mode.

| Event | omp event | Fires | Payload fields that differ | Can block or rewrite |
| --- | --- | --- | --- | --- |
| `SessionStart` | `session_start` | yes, once per session, and again for each subagent child session in the same process | The event is `{ type }` only. No `source` (`startup`, `resume`, `compact`, `clear`). Session id and file come from `ctx.sessionManager.getSessionId()` and `getSessionFile()`. | no |
| `SessionEnd` | `session_shutdown` | yes, also in print mode | `{ type }` only; 2-second budget. | no |
| `UserPromptSubmit` | `input`, `before_agent_start` | `input` no (print mode emits none, as documented); `before_agent_start` yes | `before_agent_start` has `prompt`, `reason`, `systemPrompt`. | `input` can replace the text; `before_agent_start` can replace the system prompt and add messages |
| `PreToolUse` | `tool_call` | yes | `toolName` (lower case), `toolCallId`, `input` (omp argument names, for example `path`). | block, or revise `input` |
| `PostToolUse` | `tool_result` | yes | `content`, `details`, `isError`. | patch the result, add context |
| `PostToolUseFailure` | `tool_result` with `isError: true` | not seen (no tool failed) | — | as `PostToolUse` |
| `Stop` | `session_stop` | yes, main session only | `messages` (the whole context). | `{ decision: "block", reason }` |
| `SubagentStart` | `before_subagent_spawn` | yes | `agent`, `modelRole`, `patterns`, `spawnKey`, `parentToolCallId`. | block, or change the model |
| `SubagentStop` | none | — | The child's `agent_end` and `session_shutdown` fire in the same extension. | no |
| `PreCompact` | `session_before_compact` | no: the manual `/compact` used the `smolscan` method, which returns before the event is emitted | — | cancel, or give the result |
| `PostCompact` (not an llmenv event) | `session_compact` | yes | `compactionEntry` with `summary`, `method`. | no |
| `Notification` | none | — | — | — |
| `PostToolBatch` | none (`turn_end` per model turn) | — | — | — |
| `PostModelSwitch` | none | — | — | — |
| `PermissionRequest`, `PermissionDenied` | `tool_approval_requested`, `tool_approval_resolved` | not seen; they fire only with an interactive approval prompt | `prompt`, `approvalId`, `by`. | answer the approval |

Marks: every "yes" and "no" in the Fires column is run-verified (19.8.6).
The compaction cause is source-verified: `oh-my-pi/packages/coding-agent/src/session/session-maintenance.ts:1889-1913 (v19.8.6)` returns before the emit at `:1971`.
Event shapes: `oh-my-pi/docs/extensions.md:662-883 (v19.8.6)`.

### 2.4 Command hooks from a Claude-format plugin (Review Focus 1)

Test plugin: `.tmp/omp-probe/claude-mkt/probe-plugin`, added as a local marketplace and installed in the profile.
It has a `hooks/hooks.json` that registers a shell command for `SessionStart` and `PreToolUse` (the `PreToolUse` command denies every tool), and a shell file `hooks/pre/read.sh`.

| Check | Result | Mark | Citation |
| --- | --- | --- | --- |
| Plugin installs and loads | yes: its skill, agent, and slash command load | run-verified (19.8.6) | — |
| `hooks/hooks.json` `SessionStart` command runs | no | run-verified (19.8.6) | `oh-my-pi/docs/marketplace.md:157 (v19.8.6)` |
| `hooks/hooks.json` `PreToolUse` command runs | no; the `read` tool ran and returned the file | run-verified (19.8.6) | — |
| `hooks/pre/read.sh` runs | no | run-verified (19.8.6) | `oh-my-pi/packages/coding-agent/src/discovery/claude-plugins.ts:394-417 (v19.8.6)`, `oh-my-pi/packages/coding-agent/src/extensibility/extensions/loader.ts:816-823 (v19.8.6)` |

Answer: omp 19.8.6 does not run shell-command hooks from a Claude-format plugin.
The plugin loader keeps `hooks.json` as metadata only, and it loads only `hooks/pre` and `hooks/post` files that are extension modules (`isExtensionFile`).
The llmenv fix is a bridge extension.

## 3. The user's configuration

### 3.1 Inventory

From `$CLAUDE_CONFIG_DIR` of this environment on 2026-12-21:

- Hooks in `settings.json`: 48 handlers on 15 events.
  `PreToolUse` has 18: 11 bash script handlers (`main-guard.sh`, `commit-msg-guard.sh`, `identity-guard.sh`, `bash-command-guard.sh`, and others), `llmenv config-guard`, `llmenv tmp-guard`, and 5 `llmenv hook-run` calls.
  `SessionStart` has 7, `PostToolUse` 6, `UserPromptSubmit` 4.
- `enabledPlugins`: 10 (`superpowers`, `nbl-dev`, `nbl-diag`, `nbl-qa`, `ai-native-repo`, and 5 from `claude-plugins-official`).
- Permissions: 403 allow, 19 ask, 76 deny, `defaultMode: auto`, plus `autoMode` rules.
- `outputStyle: ben`; `statusLine` is `llmenv statusline --color always`.
- MCP: `codebase-memory-mcp` (stdio) and `icm` (HTTP).
- 19 skills in `skills/`, 1 output style, 29 files in `rules/` (110 KB), `CLAUDE.md` of 20,101 bytes.

### 3.2 Features

| Feature | Used by | omp 19.8.6 | Mark | Citation |
| --- | --- | --- | --- | --- |
| Real marketplaces | superpowers, dev-commons, applied-ai | `omp plugin marketplace add <local dir>` accepted all three. `superpowers@claude-plugins-official` (7.0.2), `nbl-dev@applied-ai` (6.0.0), and `nbl-diag@dev-commons` (1.38.4) installed into the profile. | run-verified (19.8.6) | — |
| Plugin skills | superpowers (15), nbl-dev (12), nbl-diag (5) | Load and reach the model. Skill names are not namespaced (`brainstorming`, not `superpowers:brainstorming`), so a cross-reference such as "use superpowers:brainstorming" names a skill that does not exist under that name. | run-verified (19.8.6) | — |
| Plugin agents | nbl-dev (19), nbl-diag (5) | Load as `task` agent types. The Claude `tools:` value passes through as written, for example `Bash(bash "${CLAUDE_PLUGIN_ROOT}/scripts/repo-cache.sh" *)`, which is not an omp tool name. | run-verified (19.8.6) | `oh-my-pi/docs/task-agent-discovery.md:35-38 (v19.8.6)` |
| Plugin slash commands | nbl-dev (2), nbl-diag (1) | Load as `<plugin>:<command>`, for example `/probe-plugin:probe-cmd fig`, which expanded and ran. | run-verified (19.8.6) | `oh-my-pi/packages/coding-agent/src/discovery/claude-plugins.ts:353 (v19.8.6)` |
| Plugin hooks | superpowers (`SessionStart`), nbl-diag (`SessionStart`, `PreToolUse`) | Do not run (2.4). | run-verified (19.8.6) | 2.4 |
| Global instructions | `CLAUDE.md` + `rules/` | `CLAUDE.md` copied to `<agent dir>/AGENTS.md`: the model quoted the first Working Relationship rule exactly, and the last line of the file was in the request, so there is no truncation. The `rules/*.md` files do not load from there. | run-verified (19.8.6) | `oh-my-pi/docs/context-files.md:286-287 (v19.8.6)` |
| Rules files | 29 files in `rules/`, with `paths:` frontmatter or none | omp user rules need `alwaysApply: true` (full text in the prompt) or a `description` (listed, read on demand), and use `globs`, not `paths`. A file with no frontmatter falls in neither bucket. | source-verified (v19.8.6) | `oh-my-pi/docs/rulebook-matching-pipeline.md:150-157 (v19.8.6)` |
| Instructions in subagents | every subagent | omp passes no file named `AGENTS.md` to a child session. A subagent asked to quote the rule answered `NONE`, and its request had no rule text. Rules and other context file names do pass. | run-verified (19.8.6) | `oh-my-pi/docs/tools/task.md:238 (v19.8.6)` |
| Agent tool and subagent types | Agent tool, `fork`, plugin agents | `task` tool; a subagent ran in the same process and returned the right answer. No `fork` type: a child never gets the parent's conversation history. | run-verified (19.8.6) | `oh-my-pi/docs/tools/task.md:238 (v19.8.6)` |
| Auto mode and its rules | `defaultMode: auto`, `autoMode` rules | No classifier mode. The nearest built-ins are `tools.approvalMode` and `toolInterceptor.rules` with a `question` for the judge model. In run 7, under the default `yolo` mode, the model made 15 unrequested tool calls, 13 of them shell commands. | run-verified (19.8.6) | `oh-my-pi/docs/approval-mode.md:22-29 (v19.8.6)`, `oh-my-pi/docs/tools/bash.md:135 (v19.8.6)` |
| Output styles | `outputStyle: ben` | No output-style key; `APPEND_SYSTEM.md` appends to the system prompt. | source-verified (v19.8.6) | `oh-my-pi/docs/system-prompt-customization.md:29 (v19.8.6)` |
| Status line | `llmenv statusline` | Built-in presets, no command segment. | source-verified (v19.8.6) | `oh-my-pi/docs/settings.md:1032-1078 (v19.8.6)` |
| Scheduled wake-ups and cron | `ScheduleWakeup`, `CronCreate` | No scheduling tool. The `wait` tool waits for jobs only. Extensions have `ctx.setTimeout` and `ctx.setInterval`. | source-verified (v19.8.6) | `oh-my-pi/docs/tools/wait.md:17-20 (v19.8.6)`, `oh-my-pi/docs/extensions.md:607 (v19.8.6)` |
| `AskUserQuestion` | skills that ask the user | `ask` tool (an HTML form), interactive sessions only; a headless child gets a tool error. | source-verified (v19.8.6) | `oh-my-pi/docs/tools/ask.md:43-44 (v19.8.6)` |
| MCP servers | `codebase-memory-mcp` (stdio), `icm` (HTTP) | Both connected from the profile `mcp.json`: `mcp-codebase_memory_mcp` with 17 tools and `mcp-icm` with 34 tools, each one tool with subcommands. | run-verified (19.8.6) | `oh-my-pi/docs/mcp-config.md:44-51 (v19.8.6)` |
| Skills outside llmenv scope | the scope rules of llmenv | `~/.agents/skills/` loads under a named profile: skills such as `caveman` and `diffity-*` (31 entries in that dir) appeared. | run-verified (19.8.6) | `oh-my-pi/packages/coding-agent/src/discovery/agents.ts:175 (v19.8.6)` |
| Project context walk | the repo's `AGENTS.md` | Standalone `AGENTS.md` and `CLAUDE.md` load from the cwd up to the repo root, then through enclosing dirs up to home. The llmenv `AGENTS.md` loaded in a nested scratch repo. | run-verified (19.8.6) | `oh-my-pi/docs/context-files.md:64 (v19.8.6)` |
| Custom provider id | local model | A provider named `local` in `models.yml` is dropped with no warning; the same entry as `qwenlocal` works. | run-verified (19.8.6) | — |
| Non-interactive runs | `claude -p` | Print mode emits no `input` event and did not dispatch an extension slash command: `/loop-schedule off` went to the model as text. | run-verified (19.8.6) | `oh-my-pi/docs/extensions.md:789 (v19.8.6)` |

## 4. Plugin search

Search channels for each gap: npm `keywords:omp-plugin <term>` and `keywords:pi-package <term>`, GitHub `--topic oh-my-pi` and `--topic pi-extension`, and `hashgraph-online/awesome-ai-plugins`.
The curated list has no omp or pi entry.
Gaps that omp closes with a built-in feature (MCP, LSP, `ask`, subagents, model providers) are not searched.

Trust columns: repo age (first commit to 2026-12-21), contributors on GitHub, npm maintainers, last release, and install scripts.
No candidate has a `preinstall`, `install`, `postinstall`, or `prepare` script.
GitHub detects no license file for any candidate below; the license, where stated, is from `package.json`.

Load checks ran each candidate from its cache clone with `omp --profile llmenv-gap -e <entry>`, not with `omp plugin install`.
An install runs `bun install`, which fetches peer dependencies that were not read first.

### 4.1 Claude-format command hooks

| Plugin | Source | Names omp support | Loads on 19.8.6 | Closes gap | Trust |
| --- | --- | --- | --- | --- | --- |
| `omp-hooks` | `ZeR020/omp-hooks` at `e88b93d`; npm `omp-hooks@0.0.5` | yes | yes (run-verified) | partly. It ran `SessionStart`, `PreToolUse`, and `Stop` commands from `<cwd>/.omp/settings.json`, and a `PreToolUse` deny blocked the `read` tool. Stdin uses Claude field names (`tool_name: "Read"`, `tool_input`, `transcript_path`), but `session_id` holds the session file path. It does not read plugin `hooks.json`, and its user path is hard-coded to `~/.omp/agent/settings.json`, so it ignores profiles. | 1 contributor, 1 maintainer, last release 2026-07-14 (over 90 days), MIT in `package.json`. |
| `@systemfsoftware/omp-claude-compat` | `systemfsoftware/omp-claude-compat` at `1ae0a1a9`; npm 5.0.3 | yes | not checked: the install fetches the `effect` and `@effect/platform-node` peer trees | claims to run `.claude/settings.json` hooks and plugin `hooks/hooks.json` hooks (`package.json` description) | 8 contributors, 1 npm maintainer, released 2026-09-20, Apache-2.0 in `package.json`, created 2026-09-09. |
| `pi-command-hooks` | `Joynik/pi-hooks`; npm 0.2.0 | no (pi only) | not checked | runs Claude Code and Codex command hooks in pi | 1 contributor, 1 maintainer, released 2026-12-12, created 2026-11-30. |

### 4.2 Auto mode

| Plugin | Source | Names omp support | Loads on 19.8.6 | Closes gap | Trust |
| --- | --- | --- | --- | --- | --- |
| `@czottmann/pi-automode` | `czottmann/pi-automode` at `560c12e`; npm 1.18.0 | yes (repo description: "for pi (and oh-my-pi)") | no (run-verified): `model-selector.ts imports "@earendil-works/pi-tui", which omp no longer provides` | no | 241 stars, 9 contributors, 1 maintainer, released 2026-11-11, dependency `unbash`. |
| `@nickf93/omp-automode` | `NickF93/omp-automode` at `e30147b`; npm 0.2.4 | yes | no (run-verified): `Cannot find package '@oh-my-pi/pi-coding-agent'`; it imports internal paths such as `@oh-my-pi/pi-coding-agent/config/settings` | no | 1 contributor, 1 maintainer, released 2026-11-23. |
| `pi-automode-classifier` | `deepu105/pi-automode-classifier`; npm 0.5.1 | no (pi only) | not checked | — | 1 contributor, 1 maintainer, released 2026-11-25. |

The pi-tui removal is documented: `oh-my-pi/docs/extensions.md:1704 (v19.8.6)`.
Deep imports name internal files that move between versions: `oh-my-pi/docs/extensions.md:38 (v19.8.6)`.

### 4.3 Scheduled wake-ups and cron

| Plugin | Source | Names omp support | Loads on 19.8.6 | Closes gap | Trust |
| --- | --- | --- | --- | --- | --- |
| `omp-loop-schedule` | `fmguerreiro/omp-loop-schedule` at `570de3b`; not on npm | yes | yes (run-verified): `/loop-schedule` is listed by RPC `get_available_commands` | partly: a user command repeats a prompt on an interval or a cron expression in an interactive session. There is no model-callable tool, so the model cannot schedule its own wake-up. | 1 contributor, created 2026-10-08, last push 2026-10-20 (over 90 days); the shipped `dist/` bundle includes `croner`. |
| `pi-schedule-prompt` | `tintinweb/pi-schedule-prompt` at `27524c6`; npm 0.5.1 | no (pi only) | no by source: 4 files import `@earendil-works/pi-tui` | — | 131 stars, 5 contributors, 1 maintainer, released 2026-11-16. |
| `@jl1990/pi-scheduler` | npm 0.11.1 | no (pi only) | not checked | claims self-waking prompts | not checked. |

### 4.4 Gaps with no plugin needed

- Status line: candidates such as `omp-statusliney` replace the omp status line with their own content; none runs `llmenv statusline`.
  A bridge extension can call it and show the text with `ctx.ui.setStatus`.
- Output styles: `@lwlee2608/pi-output-style` and `Yivas/pi-output-styles` are pi only.
  `APPEND_SYSTEM.md` or the llmenv skill fallback covers the gap.

## 5. Gaps by owner

Each list is ordered by how much the gap blocks daily use, most first.

### llmenv

1. **No omp adapter.** llmenv must render a profile (`OMP_PROFILE`) with `config.yml`, `models.yml`, `mcp.json`, and the plugin registry (2.1).
2. **Hook bridge extension.** A static omp extension that maps the omp events in 2.3 to `llmenv hook-run --engine omp <event>` and the guard scripts, with a Claude-shape stdin, and turns a deny into `{ block: true }`. The opencode `plugin/llmenv.js` bridge is the pattern (`src/adapter/opencode/hook_bridge.rs`). `omp-hooks` (4.1) shows that the approach works, but llmenv must own it for profile paths and plugin `hooks.json`.
3. **Permissions and approval mode.** Translate `defaultMode` to `tools.approvalMode` (the omp default is `yolo`), Bash rules to `bash.patterns`, and path rules to `tools.restrictedFolders` or `toolInterceptor.rules`. A path deny is a prompt in `restrictedFolders`; an exact deny needs `toolInterceptor.rules` (2.2).
4. **Instructions in subagents.** Render the rules where a child session sees them: `RULES.md` or `rules/*.md` with `alwaysApply: true`, not only `AGENTS.md` (3.2).
5. **Rules translation.** Translate `paths:` to `globs:`, and give a file with no frontmatter `alwaysApply: true` (3.2).
6. **Plugin registry.** Render `marketplaces.json` and `installed_plugins.json` into the profile from `enabledPlugins` and `extraKnownMarketplaces` (3.2).
7. **Auto mode.** Map the `autoMode` rules to `toolInterceptor.rules` with a judge `question`, because no auto-mode plugin loads (4.2). Also omp: a classifier approval mode.
8. **Skill scope.** Keep `~/.agents/skills/` out of an llmenv environment, for example with `disabledProviders`. Also omp: profile isolation (3.2).
9. **Status line.** Show `llmenv statusline` through the bridge extension (`ctx.ui.setStatus`) (4.4).
10. **Output style.** Render the output style to `APPEND_SYSTEM.md` or keep the skill fallback (2.1).
11. **Plugin agent `tools:` values.** Translate Claude tool patterns to omp tool names, or drop them (3.2).

### omp

1. **No Claude-format command hooks** in `settings.json` or plugin `hooks.json` (2.4). The bridge (llmenv item 2) works around it.
2. **`session_before_compact` skipped** by a manual `smolscan` compaction (2.3).
3. **Named profiles read `~/.agents/skills/`** (3.2). Also llmenv item 8.
4. **No scheduling tool** that the model can call (3.2). `omp-loop-schedule` covers the user-command half.
5. **No classifier approval mode** like Claude Code auto mode (3.2). Also llmenv item 7.
6. **No `Notification`, `PostToolBatch`, or `PostModelSwitch` event**, and `session_start` has no `source` (2.3).
7. **Print mode** does not dispatch extension slash commands (3.2).
8. **Provider id `local` dropped with no warning** (3.2).

### plugin

1. **`omp-hooks`** runs Claude-shape command hooks today (4.1). It is a stopgap only: one maintainer, no release in over 90 days, and no profile support. Also llmenv item 2.
2. **`omp-loop-schedule`** gives a `/loop`-style repeat in interactive sessions (4.3). One maintainer, no push in over 90 days.

### none

1. **`fork` subagents.** omp children never inherit the conversation; the user can pass context in the task text.
2. **`AskUserQuestion`.** The `ask` tool covers interactive sessions.
3. **MCP, LSP, model providers.** omp has them built in (2.1, 3.2).

## 6. Comparison with mcode

The `mcode 0.9.1` column comes from [minimax-code-gap-report.md](./minimax-code-gap-report.md) (#4560), sections 2 and 3.
Rows join on the `Item` column of both reports.
A row marked † has a different name in one report; the omp name is given, and the mcode row is named in the cell.

| Item | mcode 0.9.1 | omp 19.8.6 |
| --- | --- | --- |
| Config dir env var (`env_vars`) | `MINIMAX_DATA_DIR` takes a full path and moves config, plugins, and state together. | `OMP_PROFILE` gives a fixed `~/.omp/profiles/<name>/`; `PI_CODING_AGENT_DIR` takes a path but moves the agent dir only. |
| Activity signal (`is_active`) | A hook sees no `MINIMAX_DATA_DIR`; the engine must come from `--engine`. | A bridge extension sets what the hook sees; `bash` children get `PI_SESSION_ID`. |
| Instructions file | Global `AGENTS.md`, capped at 32 KiB: a larger file is dropped whole. No `rules/` dir. | `<agent dir>/AGENTS.md` with no size cap in the loader (`oh-my-pi/packages/coding-agent/src/system-prompt.ts:375-408 (v19.8.6)`); a 20 KB file passed whole (run-verified). A file over 32 KiB was not tested. User `rules/` exist but need `alwaysApply` or `description` frontmatter. |
| Instructions in subagents † (not in the mcode report) | Not tested. | `AGENTS.md` is never passed to a subagent (`withoutAgentsMd`, `oh-my-pi/packages/coding-agent/src/system-prompt.ts:365-368 (v19.8.6)`; run-verified). |
| `supports_plugins` | Copied plugin dir only; no marketplaces in the public build. | Real marketplaces work through `omp plugin marketplace add`. |
| Plugin skill names † (mcode: "Claude Code plugin load") | Scoped: `superpowers:brainstorming`. | Not scoped: `brainstorming`. |
| Plugin `commands/` | Not read. | Load as `<plugin>:<command>` and run. |
| Plugin `SessionStart` hook | Ran; `additionalContext` reached the model. | Does not run. |
| Where hooks live | `hooks.json` (MiniMax format) and plugin `hooks/hooks.json` (Claude format, five tools mapped). | Extension modules only; no command hooks. |
| `hook_json`: handler shape | `type: command`, 10 s cap, fails open on timeout. | No command handler; a bridge extension owns the timeout. |
| Guard matchers on native tool names † (omp: `hook_events`: matchers) | Claude names for five tools only, and only for an exact input shape. | No names are mapped; a bridge maps omp lower-case names to Claude names. `omp-hooks` already maps `read` to `Read`. |
| `guard_hooks`: blocking | Exit 2 or `permissionDecision: deny`. | `tool_call` returns `{ block: true }`. |
| `supported_hook_events` | 11 events; `SessionEnd` did not fire. | No command events; 11 of 15 llmenv events have an extension event, and `session_shutdown` fired. |
| `settings_permissions` | `permission.json`; `auto` classifier only in the MiniMax cloud. | `tools.approvalMode` (default `yolo`), `bash.patterns`, `toolInterceptor.rules` with a local judge model. |
| `skill_copy` and skills outside llmenv scope | `~/.agents/skills/` loads whatever `MINIMAX_DATA_DIR` is; a config switch turns a root off. | Same leak: `~/.agents/skills/` loads under a named profile; `disabledProviders` can drop the `agents` provider. |
| `supports_lsp` | No LSP. | Built in. |
| `seed`: `statusLine` | `tui.customStatusLine.command` runs a command. | No command segment; an extension calls `ctx.ui.setStatus`. |
| `.claude.json` MCP servers | `mcp.json`, same shape; stdio verified, HTTP not (host down). | `mcp.json`, same shape; stdio and HTTP both verified. |
| Agent tool and subagent types | `task` tool; no `fork`. | `task` tool; no `fork`. |
| Scheduled wake-ups and cron | Cron tools exist behind the `mavis` capability. | No tool; `omp-loop-schedule` gives a user command. |
| `AskUserQuestion` | `ask_user`, not in `exec`. | `ask`, interactive sessions only. |
| Output styles | None. | None; `APPEND_SYSTEM.md`. |

Both engines share four gaps: llmenv has no adapter for either, `~/.agents/skills/` leaks into an llmenv environment, no `fork` subagent, and no output-style key.
omp is ahead on marketplaces, plugin commands, LSP, an HTTP MCP check, and the instruction size.
mcode is ahead on running Claude-format plugin hooks with no extra code.

## 7. Issues

Epic: [#4561](https://github.com/phaedrus1992/llmenv/issues/4561).
One child issue for each item of the [llmenv list](#llmenv), all in milestone v4.0.0:

1. [#4576](https://github.com/phaedrus1992/llmenv/issues/4576): render bundles into an omp profile (item 1).
2. [#4577](https://github.com/phaedrus1992/llmenv/issues/4577): hook bridge extension for llmenv hooks and guards (item 2).
3. [#4578](https://github.com/phaedrus1992/llmenv/issues/4578): translate permissions and set the approval mode (item 3).
4. [#4579](https://github.com/phaedrus1992/llmenv/issues/4579): render global instructions where subagents see them (item 4).
5. [#4580](https://github.com/phaedrus1992/llmenv/issues/4580): translate rules frontmatter to omp rules (item 5).
6. [#4581](https://github.com/phaedrus1992/llmenv/issues/4581): render the plugin marketplaces and installs (item 6).
7. [#4582](https://github.com/phaedrus1992/llmenv/issues/4582): map auto mode rules to `toolInterceptor` judge rules (item 7).
8. [#4583](https://github.com/phaedrus1992/llmenv/issues/4583): keep `~/.agents` skills out of an llmenv profile (item 8).
9. [#4584](https://github.com/phaedrus1992/llmenv/issues/4584): show `llmenv statusline` through the bridge (item 9).
10. [#4585](https://github.com/phaedrus1992/llmenv/issues/4585): render the output style (item 10).
11. [#4586](https://github.com/phaedrus1992/llmenv/issues/4586): translate plugin agent `tools:` lists (item 11).

The [omp list](#omp) and the [plugin list](#plugin) stay in this report.
Nothing is filed on `can1357/oh-my-pi` or on a plugin repo.
