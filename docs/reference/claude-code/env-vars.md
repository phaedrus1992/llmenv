<!-- markdownlint-disable MD013 -->
# Environment variables reference

Source: <https://code.claude.com/docs/en/env-vars> (fetched 2026-05-27).

Env vars control Claude Code behavior without editing settings. **Any variable can
also be set under the `env` key of `settings.json`** to apply it to every session.
The reference lists ~247 variables. Categories below; see the source for the full
table.

## Categories

**Auth / API routing**
`ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN`, `ANTHROPIC_BASE_URL`,
`ANTHROPIC_CUSTOM_HEADERS`, `ANTHROPIC_BETAS`. Cloud: `CLAUDE_CODE_USE_BEDROCK`,
`CLAUDE_CODE_USE_VERTEX`, `ANTHROPIC_BEDROCK_*`, `ANTHROPIC_VERTEX_*`,
`ANTHROPIC_AWS_*`, `ANTHROPIC_FOUNDRY_*`, `AWS_BEARER_TOKEN_BEDROCK`.

**Model selection**
`ANTHROPIC_MODEL`, `ANTHROPIC_SMALL_FAST_MODEL` (deprecated),
`ANTHROPIC_DEFAULT_{OPUS,SONNET,HAIKU}_MODEL[_NAME|_DESCRIPTION|_SUPPORTED_CAPABILITIES]`,
`ANTHROPIC_CUSTOM_MODEL_OPTION[_NAME|_DESCRIPTION]`.

**Config / directories**
`CLAUDE_CONFIG_DIR` (the one llmenv sets — points Claude Code at its config root),
`CLAUDE_CODE_API_KEY_HELPER_TTL_MS`, `CLAUDE_CODE_OTEL_HEADERS_HELPER_DEBOUNCE_MS`,
`CLAUDE_PROJECT_DIR` / `CLAUDE_PLUGIN_ROOT` (path interpolation in hooks/plugins).

**Limits / timeouts**
`API_TIMEOUT_MS`, `BASH_DEFAULT_TIMEOUT_MS`, `BASH_MAX_TIMEOUT_MS`,
`BASH_MAX_OUTPUT_LENGTH`, `CLAUDE_ASYNC_AGENT_STALL_TIMEOUT_MS`, `MAX_*` token
caps.

**Feature toggles**
`CLAUDE_CODE_DISABLE_*`, `DISABLE_TELEMETRY`, `CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS`,
`CLAUDE_CODE_ENABLE_*`, color/accessibility (`NO_COLOR`, `FORCE_COLOR`,
`CLAUDE_CODE_ACCESSIBILITY`).

**Telemetry**
`OTEL_*` (OpenTelemetry exporters/headers/resource attributes).

## Gaps vs llmenv

- llmenv sets exactly one env var: `CLAUDE_CONFIG_DIR` (via
  `ClaudeCodeAdapter::env_vars`, `src/adapter/claude_code/mod.rs:28`), pointing Claude
  Code at the materialized config dir. Correct and necessary.
- The **`env` settings key** (apply env vars to every session) is unmodeled — and
  it is the more durable way to set things like `ANTHROPIC_MODEL`, timeouts, or
  `DISABLE_TELEMETRY` than exporting shell vars. Ride this on the `settings.json`
  generator.
- Per-scope env is a natural fit: e.g. a work network scope sets a gateway
  `ANTHROPIC_BASE_URL`; a host scope sets a model default. Worth a design note on
  whether env belongs in bundles (merged `env` maps) or a dedicated block.
- Caution: `env` in settings vs the shell env llmenv exports may interact;
  document precedence (settings `env` applies to spawned subprocesses).

## Variables from the 2.1.316 to 2.1.335 release audits

Checked on 2026-12-07 against the official env-vars page and against the 2.1.337 binary.
The official changelog has no entry for 2.1.313, 2.1.315, 2.1.320, or 2.1.324.
The headings of the official changelog skip those versions.
llmenv exports `capabilities.env` into the process environment, so it can set every variable below.
A variable that Claude Code ignores in a settings `env` block still works that way.

| Variable | Added | Effect |
| --- | --- | --- |
| `CLAUDE_CODE_SUBAGENT_EFFORT` | 2.1.315 | Default effort of subagents and workflow agents: `low`, `medium`, `high`, `xhigh`, `max`. Not for forks, forked skills, or teammates. |
| `CLAUDE_CODE_DISABLE_ULTRATHINK` | 2.1.316 | `1` turns the `ultrathink` keyword off. |
| `CLAUDE_CODE_DISABLE_FEATURE_FLAGS` | 2.1.319 | `1` turns feature-flag fetching off. Remote Control and other features that need the flags stop working. Telemetry stays on unless `DISABLE_TELEMETRY` is set. |
| `CLAUDE_CODE_DISABLE_MCP_TASK_BACKGROUND` | 2.1.304 | `1` makes Claude wait for an MCP task in an interactive session. Automatic backgrounding still applies after two minutes. |
| `CLAUDE_CODE_AUTO_MODE_SERVER` | 2.1.271 | `0` stops Claude Code from asking the server to review auto mode actions. Behind a gateway, the unset default asks or denies. |
| `CLAUDE_CODE_RESUME_HINT_COMMAND` | 2.1.323 | One program name (`^\w[\w-]*$`). The exit hint then reads `<name> --resume <session-id>`. Ignored in a settings `env` block. |
| `CLAUDE_CODE_DISABLE_DEFERRED_TOOL_RESUME` | 2.1.328 | `1` skips a deferred tool call when `-p` resumes. Ignored in a settings `env` block. |
| `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS` | 2.1.182 | Ceiling in ms on idle waiting for background work after the last turn of a `-p` run. Default 600000. `0` waits without limit. |
| `CLAUDE_CODE_FULL_SIGN_IN_LINK` | 2.1.330 | `1` prints the full login URL. |
| `CLAUDE_CODE_DISABLE_RESPONSE_COMPRESSION` | 2.1.331 | `1` asks for uncompressed model responses. Ignored in project and local settings. |
| `CLAUDE_CODE_STOP_HOOK_BLOCK_CAP` | 2.1.333 | Most consecutive times a `Stop` or `SubagentStop` hook may block the end of a turn. Default 8. `0` removes the cap. |
| `CLAUDE_CODE_DISABLE_REPLAYED_THINKING_PROBE` | 2.1.334 | `1` turns off the two retries after an unrecognized `400` or `422` (one unchanged, one without earlier thinking blocks). |
| `CLAUDE_CODE_DISABLE_AGENT_PROGRESS_SUMMARIES` | 2.1.323 (release audit) | Not on the official page. In the 2.1.337 binary. The release audit reads the changelog as: turns off subagent progress summaries and the model requests that write them. |
| `CLAUDE_CODE_DISABLE_POWERSHELL_PARSER_OVERLAP` | 2.1.333 (release audit) | Not on the official page. In the 2.1.337 binary. The effect is not documented. |

`DISABLE_COMPACT` is not new, but since 2.1.311 a settings file or a mod can only turn compaction off with it.
The official page documents the value `1` only, so a value of `0` is not a way to turn compaction back on.
