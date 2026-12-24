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

## Changes in Claude Code 2.1.336 to 2.1.347

Audit date: 2026-12-24.
Binary: Claude Code 2.1.358.
Each name below is a string in that binary.
Sources: the [env-vars page](https://code.claude.com/docs/en/env-vars) and the [changelog](https://code.claude.com/docs/en/changelog).
The "Release" column is the changelog release that added or changed the variable.
A variable marked "changelog only" has no row of its own on the env-vars page.

| Variable | Release | Effect |
| --- | --- | --- |
| `CLAUDE_CODE_RETRY_WATCHDOG_MAX_SUBAGENT_MODEL_LIMIT_WAIT_MS` | 2.1.336 | Ends the wait of a subagent at some usage limits in unattended retry mode (changelog only). |
| `BASH_DEFAULT_BACKGROUND_TIMEOUT_MS` | 2.1.336 | Lengthens the default time limit of background shell commands in Agent SDK and cloud sessions (changelog only). |
| `CLAUDE_CODE_WEBFETCH_SILENCE_MS` | 2.1.336 | Time limit for a WebFetch with no data. The default is `30000` from 2.1.336. `0` turns the limit off. With `0` or a value above `60000`, a fetch can still time out after 60 seconds with no data. |
| `CLAUDE_CODE_DISABLE_UNCHECKED_ACTIONS_ERROR` | 2.1.337 | `1` keeps `is_error` false when auto mode could not check an action. Read from the launch environment only. |
| `CLAUDE_CODE_DISABLE_TERMINAL_TITLE` | 2.1.337 (in a fix) | `1` turns off terminal title updates and the model request that makes a session title. |
| `CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG` | 2.1.339 | `1` turns off the "This session belongs to another account" dialog. From 2.1.341 it also lets `claude -p` continue (changelog only). |
| `CLAUDE_CODE_GOOGLE_CREDENTIAL_HOSTS` | 2.1.341 | Hosts besides Google that a Google Cloud credential file can name, as `host` or `host:port`. |
| `CLAUDE_CODE_DISABLE_SHELL_HEAD_START` | 2.1.327, 2.1.346 | `1` stops the early run of shell startup files and, on Windows, the early PowerShell start. 2.1.346 extends that early start to Bedrock, Vertex, Foundry and sessions with telemetry off. |
| `CLAUDE_CODE_ENABLE_FINE_GRAINED_TOOL_STREAMING` | 2.1.346 | `0` turns off the stream of tool inputs, which 2.1.346 also turned on for Bedrock on AWS GovCloud. |
| `CLAUDE_CODE_ATTRIBUTION_HEADER` | 2.1.346 | `0` omits the attribution block and, from 2.1.346, `cc_entrypoint` in gateway requests. |
| `OTEL_LOG_SYSTEM_PROMPTS` | 2.1.346 | Puts custom and appended system prompts on OpenTelemetry trace spans. Off by default (changelog only). |
| `CLAUDE_CODE_DISABLE_MCP_TASKS` | 2.1.347 | `1` turns off MCP tasks, which are long-running tool calls (changelog only). |
| `CLAUDE_CODE_DISABLE_EXPERIMENTAL_BETAS` | 2.1.347 | `1` removes pre-release beta headers and fields. 2.1.347 added one beta header to cloud and gateway requests. |
| `CLAUDE_STREAM_IDLE_TIMEOUT_MS` | 2.1.347 | Stream idle limit, minimum `300000`. From 2.1.347 the first response wait on gateways and clouds ends at 5 minutes. |

Two changes in the same range affect variables that already existed:

- From 2.1.339, a numeric variable reads `64k` as 64000 and ignores a duration such as `60s`.
- From 2.1.345, `CLAUDE_CODE_SUBPROCESS_ENV_SCRUB` on Linux no longer stops Bash from a load of `~/.profile`.
