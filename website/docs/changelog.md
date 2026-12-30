---
id: changelog
title: Changelog
slug: /changelog
sidebar_label: Changelog
---

{/* GENERATED FILE — do not edit by hand. Regenerate with `scripts/sync-changelog-doc.sh`. */}

<!-- markdownlint-disable MD013 -- entries are one dense bullet per change, not wrapped prose -->

# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## Version 4.x

## [Unreleased] - ReleaseDate

4.0 is a small major so far. There is one breaking change — `session_log`'s boolean shape (`file: true`, `verbose: true`) is no longer translated to the per-sink mapping behind the scenes, and is now a parse error that names its replacement (#744). Alongside it, one restriction is loosened: `native.claude_code.permissions` is accepted rather than rejected, layering additively so the catch-all can carry Claude-Code-only permission keys llmenv doesn't model — without giving a `native:` block a way to weaken what the renderer produced (#750).

Everything shipping on the 3.x line is inherited; those entries live in `CHANGELOG-3.md` (Version 3.x on the docs site).

### Removed

- **Breaking:** the boolean `session_log` shape is gone. `session_log: { file: true, transcript: false, verbose: true }` parsed until now by being translated to the per-sink form behind the scenes; it is rejected outright in 4.0. Each sink is a mapping — `file: { enabled, level }`, `transcript: { enabled, level }` — and `verbose: true` becomes `level: debug` on whichever sink should capture prompts and tool calls, which means the two sinks can now differ. The parse error names the replacement; it does not rewrite your config. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#session_log) (#744)

### Added

- `features.launch_proxy`: `llmenv launch claude_code` can start a local HTTP proxy for the session that rewrites outbound Anthropic API requests (headers and JSON body) per declarative rules before forwarding them — e.g. trimming Claude Code's injected system prompt, or setting a field (like `thinking`) the request would otherwise omit. No TLS interception is needed, since Claude Code already respects `ANTHROPIC_BASE_URL`; an existing value there (a corporate gateway, say) is chained through rather than clobbered. Each rule can be gated by AND-combined conditions (header/body presence, absence, equality, or regex/substring match) before applying `set` (upsert), `remove`, or `strip` — and a rule whose target no longer exists, because Claude Code's request shape changed, is skipped with a logged warning instead of breaking the session. Off by default, Claude Code only. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#api-proxy-featureslaunch_proxy) (#1289)
- `llmenv launch <engine>` resolves the environment the way `export` does and then runs the engine (`claude`, `codex`, `crush`, or `opencode`, by binary name or engine id) as a supervised child process — inherited stdio, the resolved environment layered on top, and an exit code mirroring the engine's (`128 + signum` when it dies by signal). SIGINT/SIGTERM/SIGHUP are ignored by `llmenv` itself so it can't exit ahead of the engine and orphan it mid-shutdown. No shell integration required, so it behaves the same from an interactive shell, a script, CI, or an IDE task; `export` and `hook` stay available for callers that only want the variables. Unix only. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#launch) (#1056)
- A Codex adapter, PATH-gated like the others: with `codex` on `PATH`, llmenv materializes `config.toml` into a `codex/` subtree and exports `CODEX_HOME`. It renders MCP servers, the merged `AGENTS.md` (via `model_instructions_file`), and the lifecycle hooks you declare in `capabilities.hooks` — Codex takes the same nested matcher-group shape as Claude Code and uses the same event names, so they map across without translation. A hook on an event Codex lacks (`Notification`) or using an `mcp_tool` handler is skipped with a warning rather than written somewhere Codex ignores. llmenv also wires its own hooks for Codex — the config-source context, the managed-cache write guard, read-once dedup, the ICM memory and session-log lifecycle events, and throttle when configured — which work because Codex reads the same `hookSpecificOutput`/`additionalContext` shape Claude Code does. Permissions, statusline, auth, plugins, and doctor checks are tracked separately and are listed with their issue numbers in the docs rather than failing quietly. An MCP server using the SSE transport is skipped for Codex with a warning — Codex speaks stdio and streamable HTTP only, and rendering SSE as a URL would produce a server it silently treats as streamable HTTP and then can't talk to. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#the-codex-adapter) (#233)
- The Codex adapter applies `init.seeded_settings` to `config.toml` the same way Claude Code applies it to `settings.json` — a key you've elected to seed is merged in once and left alone on every re-render, never overwriting a value the folder or Codex itself already set. A security-sensitive Codex key (`approval_policy`, `sandbox_mode`, `sandbox_workspace_write`, `trusted_projects`, `shell_environment_policy`) is refused with a warning rather than seeded, since llmenv doesn't model Codex permissions yet (#1102) and a seeded value there could silently run Codex less restrictively than `capabilities.permissions` establishes on every other engine. Codex needs no install-method seed the way Claude Code does, since it detects its own install method (`brew`, `npm`, standalone, …) in-process from its own executable path; and it has no statusline seed either, because `tui.status_line` is a fixed list of built-in item identifiers rendered natively, not an external-command hook the way Claude Code's `statusLine` is — there's nothing for `llmenv statusline` to attach to. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#seeded-settings) (#1104, #1107)
- The Codex adapter inherits session transcripts (`sessions/`, `archived_sessions/`), prompt-recall history (`history.jsonl`), and the cached login (`auth.json`) across `CODEX_HOME` hash changes — the same durable-state relocation Claude Code already has for `projects/`/`session-logs/`/`history.jsonl`, so a config edit or version bump no longer empties `/resume` history or forces a fresh login. `history.jsonl` is copied in once and never overwritten; `auth.json` gets a newest-`mtime`-wins capture instead, so a re-login or token rotation propagates rather than pinning the first-ever credential forever. Every copied file's permissions are forced to owner-only regardless of the source's mode, since `std::fs::copy` otherwise carries the source's mode — including a looser one — into the destination. Of the six SQLite databases Codex also writes into `$CODEX_HOME`, three — `goals_1.sqlite`, `memories_1.sqlite`, `queue_1.sqlite` — get the same treatment: symlinked into the durable store along with their `-wal`/`-shm` sidecars, since each holds data (per-thread goals, generated memory content, pending queued messages) with no other durable source. The other three (`state_5.sqlite`, `logs_2.sqlite`, `thread_history_1.sqlite`) are deliberately left alone — two rebuild themselves from `sessions/` on their own, and the third is a 10-day-retention diagnostic log (#1420). See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#durable-state-inheritance) (#1105, #1420)
- The Codex adapter renders `capabilities.permissions` as a Codex permission profile, filesystem access only: `Read`/`Edit`/`Write`/`MultiEdit` path rules become `[permissions.llmenv.filesystem]` entries (`read`/`write`/`deny`, with `deny` winning over `write` winning over `read` at the same path, matching Codex's own precedence), and the profile is activated with `default_permissions = "llmenv"` — writing the profile alone would otherwise be dead config, since Codex only applies a named profile once one is selected. This is all-or-nothing per config: a `Bash`, `WebFetch`, or `ask`-tier rule has no Codex equivalent at all (no per-command allowlist, no per-rule "ask" posture — only the global `approval_policy`/`sandbox_mode`), and rendering the mappable subset while dropping the rest would produce a profile that looks more complete than it is, so a single such rule refuses the whole profile rather than rendering part of it. `network.domains` stays unmodeled — meaningfully rendering it also requires modeling `network.enabled`/`network.mode`, a bigger, separate sandbox/network-vocabulary gap. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#permissions) (#1102)
- `llmenv doctor` reports Codex-specific diagnostics when Codex is an installed adapter: whether the `#1102` permission profile will render or was refused (and why), any MCP server using a transport Codex can't speak (SSE), and whether an already-materialized `config.toml` is valid TOML — all without requiring an `export`/`regenerate` run first. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#doctor) (#1100)
- The Codex adapter folds `capabilities.rules` bodies (frontmatter stripped, each with a provenance comment) into the same `AGENTS.md`/`model_instructions_file` content instead of dropping them, since Codex has no `rules/*.md`-with-glob-frontmatter convention the way Claude Code and opencode do — a lossy transform (a rule's path-scoped, conditional application becomes unconditional prose), but the only target Codex has. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#rules) (#1103)
- The Codex adapter writes first-class skills (`capabilities.skills`) and the built-in `llmenv` skill the same way Claude Code does, then registers each one with an explicit `[[skills.config]]` entry naming its materialized path — Codex has no auto-discovery for `skills/`, so a skill written but not registered would never be seen. Plugin-installation metadata and LSP config are verified-absent from Codex's own source rather than deferred: there is no analogue of `installed_plugins.json` and no `[lsp]`/`Lsp` config surface to render. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#skills) (#1106)
- `llmenv launch` accepts `--scope`, `--tag`, and `--compress`, which mean exactly what they do for `export` — including the warning when a requested scope isn't active. `launch` always resolved the scopes the working directory and environment made active, so anyone using `--scope` to pick between environments could do it with `export` but not with the command that supersedes it. The flags may appear either side of the engine name; everything after `--` is still the engine's, so an engine with its own `--scope` is reachable there. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#launch) (#1384)
- `native.claude_code.permissions` is accepted instead of rejected, making the catch-all the escape hatch for Claude-Code-only permission keys llmenv doesn't model (`additionalDirectories`, `disableBypassPermissionsMode`, and whatever ships next) without waiting on a neutral-schema field. It's safe to accept because the merge is additive: `allow`/`ask`/`deny` append to what was rendered rather than replacing it, `deny > ask > allow` authority is re-applied afterwards, rule strings get the same `Write` → `Edit` normalization as `native_permissions`, and every other key overwrites. `defaultMode` is rejected here — it's modeled as `capabilities.permissions.default_mode`, and allowing it would let anything that can author a `native:` block set `bypassPermissions` and switch the permission system off. A fragment can tighten permissions or add unmodeled keys; it cannot loosen what the renderer produced — an omitted or `null` `deny` leaves the rendered one intact. `native.claude_code.hooks` still hard-errors, since an array of matcher groups has no unambiguous additive merge. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#nativeclaude_codepermissions) (#750)
- `llmenv launch` relaunches the engine after a crash, reusing the already-resolved environment instead of re-running resolution. `--auto-restart` skips the confirmation prompt; either way, restarts are capped at 3 attempts within a rolling 5-minute window so a crash loop doesn't loop forever. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#launch) (#1284)
- `llmenv launch` notices when `config.yaml` or a bundle changes while the session is running and surfaces a warning in the agent's own context on its next turn, since the ambient shell hook that used to catch this on the next prompt is gone under `launch`. Detection only — it never re-materializes or restarts on its own account, and it works for every engine `launch` supports. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#launch) (#1286)
- `llmenv launch` notices when the cached Claude Code OAuth credential is close to expiry (or already expired with no live refresh token) and surfaces a warning the same way, pointing at `llmenv login`. Detection and notice only — llmenv doesn't perform the refresh itself; Claude Code does that on its own, and llmenv only caches the result. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#launch) (#1285)
- `features.sandbox`: `llmenv launch <engine>` can run the engine in a container (`docker`/`podman run --rm`) instead of directly on the host, wrapped by the same crash/restart supervision as a host launch. `runtime: auto` probes `PATH` for `podman` then `docker`; `--container`/`--no-container` override `features.sandbox.enabled` for one invocation. The project tree is bind-mounted read-write at `/workspace` (and set as the working directory), `SSH_AUTH_SOCK` is bind-mounted read-only when present, and the resolved/materialized environment is written to an owner-only `--env-file` rather than a live mount of `~/.config/llmenv` (or `-e` flags, which would put every value on `docker`/`podman`'s own argv). The container runs with `--cap-drop=ALL`, `--security-opt=no-new-privileges`, and `--user <uid>:<gid>` by default. For Claude Code with an `ANTHROPIC_API_KEY` present, the raw key is sealed via a local [icebreaker](https://github.com/windowlickers/icebreaker) proxy instead of being forwarded into the container; `features.sandbox` and `features.launch_proxy` can't both be enabled on the same launch yet. Off by default. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1080, #1648, #1649, #1650, #1651)
- `features.sandbox.forward_ssh_agent` (default `true`) turns off the `SSH_AUTH_SOCK` bind-mount sandbox mode otherwise does unconditionally. A running SSH agent socket is a full signing oracle for that identity, not a reduced-privilege view of it, so a user who wants the sandbox's filesystem/host isolation without also handing the container that reach can now decline it per project. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1671)
- `llmenv launch` prints a one-line stderr notice at launch time whenever sandbox mode actually bind-mounts the host's `SSH_AUTH_SOCK` into the container — previously the exposure was documented but silent at launch. Mirrors the existing unsealed-credential warning (#1669) and names `features.sandbox.forward_ssh_agent: false` as the opt-out. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1687)
- `features.sandbox.image: null` now resolves to llmenv's own published default sandbox image (`ghcr.io/phaedrus1992/llmenv-sandbox`) instead of failing the launch — previously sandbox mode needed a user-supplied image with no default at all. The image is deliberately minimal, libc and CA certificates only, with no engine binary baked in; llmenv bind-mounts the resolved host engine binary into the container and execs it directly, so any image with a compatible libc works regardless of what's on its own `PATH`. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1653)
- A sandboxed `llmenv launch claude_code` now bind-mounts the materialized Claude Code config directory (`CLAUDE_CONFIG_DIR`) into the container read-only — previously it wasn't mounted at all, so `mcpServers`, skills, plugins, and settings were invisible to the containerized engine. When ICM's MCP server address is a loopback address (the common case, since it usually names this same machine), a patched copy of `.claude.json` with the address rewritten to the container's gateway host is overlaid on top, mirroring the existing icebreaker credential-proxy rewrite — otherwise `127.0.0.1` inside the container would mean the container itself, not the host running ICM. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1652)
- `llmenv doctor` reports whether `features.sandbox` can actually run: the configured container runtime (`docker`/`podman`) is on `PATH`, the `icebreaker` binary is on `PATH`, and the configured image is pullable — checked with `manifest inspect` against the registry directly, not a real `pull`, so it costs no bandwidth or disk on every doctor run. Previously a missing runtime or unreachable image only surfaced as a launch-time failure. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1654)
- The config-dir mount #1652 added for a sandboxed `llmenv launch claude_code` now applies to crush, opencode, and codex too — each adapter's materialized config directory is bind-mounted into the container, and any MCP-server URL in it pointing at loopback is rewritten to the container's gateway host the same way ICM's was for Claude Code (JSON `mcpServers`/`mcp` for Claude Code/Crush/opencode, TOML `mcp_servers` for Codex). Generalizing it surfaced a gap the Claude-Code-only scope had been masking: Codex keeps a runtime-written OAuth credential (`auth.json`) outside its own materialized config the same way Claude Code keeps `.credentials.json`, and mounting the directory without masking it would have handed the container a live credential llmenv never wrote — it now gets the same `/dev/null` overlay `.credentials.json` already had; Crush and opencode have no such file to mask. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1698)

### Changed

- The Codex adapter now delivers the session-start memory block too (`[ICM MEMORY CONTEXT (session start)]`). Codex reads `SessionStart` `additionalContext` as model context, and llmenv used to drop it. See [`hook-run`](https://phaedrus1992.github.io/llmenv/docs/commands#hook-run) (#2142)
- `--scope ID` naming a scope that isn't active now resolves nothing — no tags, no bundles — instead of falling back to every active scope. The warning has always said "no bundles will fire for this scope"; the code did the opposite of narrowing. Applies to `export` and `launch` alike, and both still warn and exit 0 rather than failing. It matters most under `launch`, which injects the result straight into an agent whose interface clears the screen a moment later, so a typo'd scope handed it every active scope's MCP endpoints and credentials with nothing visible to say so. If you relied on an unmatched `--scope` exporting everything, drop the flag. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#export) (#1399)
- `PATH` resolution skips *every* non-absolute entry, not just the empty one. A shell resolves `.`, `bin`, and an empty entry alike against the working directory, so `PATH=".:/usr/local/bin"` let llmenv pick `./claude` over the installed one — the hijack the empty-entry guard exists to prevent, one character apart. Nothing llmenv looks up (`claude`, `codex`, `crush`, `opencode`, `mcp-proxy`, `uvx`, `icm`) is expected at a relative path; if yours is, give it an absolute `PATH` entry (#1400)

### Fixed

- `llmenv login`, `llmenv setup`'s engine handoff, and `llmenv edit` supervise their child the way `launch` does, instead of waiting under the default signal disposition. A signal aimed at `llmenv` alone — a supervisor, a script, `kill <pid>` — used to kill it and leave the child running: `claude auth login` writing a credential into a temp directory nothing would read, or a full-screen editor with the shell drawing a prompt over it. llmenv now keeps waiting and reports the child's own status. A terminal Ctrl-C still reaches the child directly, since the terminal delivers it to the whole foreground process group. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#edit) (#1385)
- `llmenv hook-run --engine <unknown>` fails, naming the valid engine ids, instead of running the hook against whatever adapter the environment looked like. The fallback announced itself only through a `warn!`, which llmenv's ERROR-only default log filter discards, so a typo'd or stale `--engine` silently read a different engine's config. Omitting the flag is unchanged. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#hook-run) (#1386)
- `llmenv launch` forwards SIGTERM and SIGHUP to the supervised engine instead of swallowing them. Ignoring every signal was right for a terminal Ctrl-C — the whole foreground process group already gets it — but wrong whenever a supervisor targets `llmenv`'s pid alone (`docker stop` signalling PID 1, systemd `KillMode=mixed`, a CI runner or IDE task doing `kill <pid>`): the engine never learned to shut down and nothing exited until that caller's SIGKILL deadline. SIGINT is still deliberately not forwarded, since the engine already has its own copy and a second one reads as a double Ctrl-C, which many agents treat as "force quit". `launch` still never exits on its own account, so the status you get is always the engine's. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#launch) (#1383)
- A rejected environment variable name whose first character is multi-byte no longer reports a character that isn't in the name. The check read the leading *byte* and printed it as a character, so `llmenv` blamed e.g. `Ã` for a name starting with `é`. The name was rejected either way — only the message was wrong (#1387)
- Codex wires the per-turn lifecycle hooks it was missing: `turn_start` when a memory backend resolved for the scope, `stop` for the task tracker and slippage self-critique, the slippage rule-reinjection hook, and the session-log turn capture set. Only `SessionStart`/`SessionEnd` were ever registered, so a Codex scope with `features.memory` got the MCP server but never the recall that fires each turn, and the task tracker's Stop reminder never ran at all. The session-log set is Claude Code's minus `Notification`, which Codex has no event for. Both adapters now read the same gates rather than each deriving its own, and `llmenv doctor`'s lifecycle-hooks report covers Codex too instead of only Claude Code. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#hooks) (#1435)
- `llmenv doctor` no longer reports a bundle directory it cannot stat as one that does not exist. A permission-denied `bundles/<name>` came out as "declared but directory does not exist", which points at the wrong fix; the underlying error is now surfaced instead. The adapter cache version-skew scan got the same treatment — it warns that it could not check rather than silently reporting the adapter has no cached builds. Four more spots that folded a stat error into a wrong answer went with them: a marketplace clone that cannot be read no longer reads as "not synced" or skips its pin check silently, a plugin whose `skills/` directory cannot be stat'd no longer contributes zero skills without saying so, and an unreadable `SKILL.md` is no longer reported as missing (#1436)
- opencode wires the same per-turn lifecycle hooks Claude Code and Codex do: `turn_start` for per-turn memory recall, `stop` for the task tracker and slippage self-critique, the slippage rule-reinjection hook, and the session-log turn capture set (narrowed to the four events opencode actually dispatches — it has no `Notification`, `SubagentStop`, or `PreCompact`). An opencode scope with `features.memory` configured got the MCP server but never the recall that fires each turn, the same gap #1435 closed for Codex. `llmenv doctor`'s lifecycle-hooks report now covers all three adapters. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#hooks) (#1439)
- A `Read` tool call no longer fires `hook-run pre_tool_use` twice on Claude Code and Codex. Read-once dedup's matcher-scoped registration and session-log capture's unmatched registration both matched the same call, so `repeat_detect`'s loop-breaker tripped at half its configured threshold and `read_once` reported a file's first read as already read (#1442)
- `llmenv doctor`'s cache-directory-writable check no longer reports a stat error — permission-denied on a parent directory, say — as the cache directory simply not existing. Same class of fix as #1436, extended to the one spot it didn't already cover (#1445)
- Engine detection resolves `PATH` directly instead of shelling out to `which`, so an installed engine no longer looks missing on an image that ships without `which` — routine for distroless and minimal containers. Previously both "not installed" and "couldn't run `which`" produced the same answer, which `llmenv launch` reported as a flat "not found on PATH — install it" for an engine that was present and runnable (#1382)
- Folding a pre-existing Codex SQLite DB (`goals_1.sqlite`, `memories_1.sqlite`, `queue_1.sqlite`) into the durable state dir now decides fold-or-keep once from the base file and applies it to the `-wal`/`-shm` sidecars together, instead of letting each sidecar pick its own winner and risk folding a base file from one point in time alongside a WAL sidecar from another. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#durable-state-inheritance) (#1449)
- That same fold is now skipped, with a retry on the next `export`, when a DB's base file still looks unmigrated and its `-shm` sidecar exists — evidence a Codex process may have it open in WAL mode. Folding a live DB risked copying a torn snapshot or stranding the running process's writes on an orphaned inode after the symlink swap. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#durable-state-inheritance) (#1448)
- That same skip-when-live check now covers the whole SQLite family (base file, `-wal`, `-shm`), not just the base file. A prior fold that partially failed — symlinking the base but not a WAL sidecar — left the base looking fully migrated, so the check on it alone missed the still-real, potentially-live sidecar and folded it with no liveness protection at all. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#durable-state-inheritance) (#1450)
- Capturing a folder's `auth.json` back into the durable store no longer risks persisting a torn credential. Codex writes `auth.json` by truncating and rewriting it in place rather than atomically, so a capture racing a token refresh could read a partial file and corrupt every folder's inherited credential until the next login. The read is now bracketed by a stability check plus a JSON-validity backstop, and discarded (with a retry on the next `export`) if either fails. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#durable-state-inheritance) (#1451)
- The statusline's `scopes` widget no longer shows a stale tag set after `$LLMENV_EXTRA_TAGS` changes mid-session. The widget read tags from the materialized `llmenv-status.json` snapshot, written only by `llmenv regenerate` — and even a regenerate didn't help within the same shell, since the materialized cache folder is keyed by the active tag set and a running session's `CLAUDE_CONFIG_DIR` stays fixed to the old folder until the shell restarts. `scopes` now re-reads `$LLMENV_EXTRA_TAGS` live on every render and unions it onto the snapshot's tags; every other tag source (host, user, OS, network, project, content scopes) still only refreshes on the next regenerate. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#statusline) (#1538)
- The statusline's `plugins`, `mcps`, and `throttle` widgets no longer trust a stale, tag-gated count after `$LLMENV_EXTRA_TAGS` changes mid-session — the same root cause #1538 fixed for `scopes`. `plugins` resolves purely from top-level config, so it now recomputes live on every render, same as `scopes`. `mcps` and `throttle` need the merged manifest's bundle-contributed data to re-resolve, which isn't cheaply available at render time, so they instead show a staleness marker (⚙️ by default) whenever a live tag isn't already in the last regenerate's snapshot. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#statusline) (#1547)
- The redundant-`context-mode:context-mode`-declaration warning no longer logs on every `llmenv statusline` render. #1547 moved the `plugins` widget's resolver onto the render hot path, so a `warn!` meant for a one-time config nudge fired on every render instead; it now logs at `debug!` there, matching this file's other best-effort collectors, while `llmenv regenerate`'s own resolve — interactive and user-invoked — still logs it at `warn!`. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#statusline) (#1551)
- A tilde-prefixed config path (`~/...`) is expanded before it's loaded, instead of only being rejected by a debug-only assertion that a release build silently skipped, leaving the path unexpanded and the load failing with a confusing "file not found" (#1577)
- A project name (`.llmenv.yaml`'s `name:` field) containing control characters — an ANSI escape or an embedded newline — no longer reaches session-log search content unescaped, closing a gap where tags and bundles were already sanitized but the free-form project name was not (#1578)
- A `PreToolUse` gate on opencode denies the tool call when its hook cannot run, instead of letting the call through. The session-log `PreToolUse` entry carries that fail-closed run and replaces the gate's own entry, so one hook runs per call (#1442). See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#hooks)
- Stop showing `pr: gh failed` on a branch with no open PR. Real `gh` prints "No pull requests found" with a capital N, and that now counts as no PR. [fix:statusline] [#2975]
- Print a hint to add the next step when `llmenv task done` closes the last open task in a session. The all-done stop reminder now says that a question blocks only its own step, and that a running CI job is not a stop point. `task session start` without tasks suggests adding the known steps. [fix:task] [#2987]
- Stop reading the keychain on every shell prompt when the credential is expired. A dead read is held back for five minutes, and a dead folder credential is no longer written over the cache. [fix:auth] [#3008]
- Run `lsof` in the once-a-day stale `state/tmp` check only when an entry is a candidate. When no entry is stale, the SessionStart hook no longer waits 0.4 to 2.7 s. [fix:materialize] [#3031]
- Block an opencode `failClosed` hook that exits with any code other than 0 or 2, or dies on a signal. Such a hook used to let the call through. A block from a SessionStart or PostToolUse hook now reaches the agent, hook errors print where they occur, and a malformed hook table is named on every request. [fix:opencode] [#2979]
- Show warnings on stderr by default. `RUST_LOG` still overrides the level. [fix:cli] [#3061]
- Write hook commands with llmenv's absolute PATH location, so a repository that holds its own `llmenv` file cannot run in its place. A bare `llmenv` is used only when no absolute PATH folder holds it. [fix:hook] [#2956] See [the troubleshooting page](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#a-program-is-reported-as-not-found).
- Panic instead of writing a stdio server as a remote `http` server, if a stdio value ever reaches the remote renderer. A wrong `type` no longer reaches a config. [fix:adapter] [#2992]
- Fail the cache size estimate when a path cannot be stat-ed or a directory cannot be listed, instead of reporting zero bytes. [fix:materialize] [#3038]
- Match git's "not a git repository" message without case in the task tracker, the memory project check, and the CLI git-repo check. [fix:task] [#3040]
- Stop `llmenv clean` from logging clock skew for a cache entry written during the GC run. The skew log now names the entry path. [fix:materialize] [#2954]
- Compute the peak widget window from the zone database, so a countdown across a DST change counts the real hours. The old rule was one hour off on that day. A zone that cannot be read shows `unknown` and logs an error. [refactor:statusline] [#3063]
- Stop `llmenv doctor` from reporting a failed codebase-memory GC when SQLite removes a `-wal` or `-shm` file during the scan. The false failure also forced an `lsof` run. [fix:cache-gc] [#3078]
- Report an index database whose age cannot be read, even when a server has it in use. Before, that failure was dropped silently. [fix:cache-gc] [#3078]
- Return an error for an unreadable keychain credential instead of falling back to the file credential, and name the fix. [fix:keychain] [#3067]
- Report a failed keychain delete as an error, not as "not found". [fix:keychain] [#3068]
- Show a partial prunable cache size as "at least N" in the status line and the stale-tmp hint. [fix:materialize] [#3058] [#3069]
- Log a failed ICM or session-log stat at warn, with the fix, instead of at debug. [fix:status] [#3062]
- Report failed credential drops in the `clean` and `doctor` GC summaries. [fix:gc] [#3073]
- Skip the codebase-memory folder that `features.codebase_memory` uses in the state GC. [fix:gc] [#3075]
- Judge a symlink by its own age in the cache GC and the session-log reaper. [fix:gc] [#3076]
- Name the cause of each failed cache removal, and log a clock-skew entry once per run. [fix:gc] [#3077]
- Log an unreadable working directory as an error, with the fix. Matching scopes still read as unmatched. [fix:scope] [#3070]
- Reject a widget `display` value that the widget does not accept, and name the allowed values. [fix:config] [#3059]
- Treat only an absent `git config` key as "not found", and scrub credentials from git errors. [fix:git] [#3053]
- Migrate the bare `llmenv statusline` command in existing statusLine settings, and keep other values. [fix:adapter] [#3051]
- Log the context and errors of the OpenCode SessionEnd hook. [fix:opencode] [#3037]
- Log the first failed `gh pr view` attempt, and name the fix when the lookup fails or times out. [fix:statusline] [#3036]
- Keep the template comments in `config.yaml` when `llmenv init` seeds settings. [fix:init] [#2964]
- Refuse a plugin whose marketplace name differs from the name in its manifest, and name the fix. [fix:plugins] [#3048]
- Fail the hook when a bundle file key contains `..`, and name the bundle, the key, and a fix. The command used to fall back to a relative path that could run a different file. [fix:hook] [#3120]
- Log the cause at five error paths that used to fail silently, such as a bad `config.yaml` in `llmenv upgrade` and a plugin error on the status line. Read-once now passes a file through when its modification time is unknown, instead of treating the time as `0`. [fix:errors] [#3109]
- Stop cache cleanup and bundle file writes from following a link that appears during the write. An unreadable cache folder is now logged and is not repaired during cleanup. [fix:materialize] [#3203]
- Stop state file copies, state log rotation, and the recall ledger from following a link. A link no longer redirects a copy, a rotation, or a timestamp update to its target. [fix:materialize] [#3139]
- Show the agent a notice for MCP proxy pidfile and log failures, probe server errors, lock reclaims, dropped scope tags, and hook notices that lacked a fix. Each notice names the path or server and the fix. [fix:agent] [#3217]
- Show the session-log rotations that a `llmenv doctor` prune removed before it failed, so a partial prune no longer hides them. [fix:doctor] [#3334]
- Name the slippage stats log and its fix in the Write deny for an unreadable or corrupt log. The deny no longer tells the agent to read the file it tried to write. [fix:hook] [#3332]

### Security

- `llmenv-task`'s `save_task`/`load_task` now validate a task's slug before building a filesystem path from it, the same check `resolve_identifier` already applied. Extracting `task` into its own published crate (#1461) made `Task::slug` a public field, so code holding a `Task` could set it to a path-traversal payload (`../../etc/passwd`) and reach outside the task store; the one caller inside `llmenv` itself already validated first, so this closes the gap for any other caller rather than an exploit shipped so far (#1465)
- `llmenv launch` warns on stderr when sandbox mode is active, the resolved environment carries a credential-shaped variable (`*_API_KEY`/`*_TOKEN`/`*_SECRET`), and the engine isn't Claude Code. icebreaker's sealed-token protection is scoped to Claude Code only, so every other engine still receives that raw credential inside the container as-is — the warning at least makes the gap visible instead of silent. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1669)
- Releases now carry a **signed** SLSA build provenance attestation, verifiable with `gh attestation verify <binary> --repo phaedrus1992/llmenv`. Previously each release shipped a `<asset>.intoto.jsonl` written by a hand-rolled step in the release workflow: it had no signature or certificate chain, so anyone who could write a release asset could rewrite it, and it named a `slsa-github-generator` builder that was never invoked. The `slsa-verifier` command printed in every release's notes could not succeed against it. The unsigned file is gone, and the notes now print a command that works. Releases up to v3.11.0 still carry the old file — ignore it (#1412)
- `llmenv upgrade` verifies the downloaded binary against the SHA-256 published in the release's `checksums.txt` before installing it, and fails closed — a release with no checksums, or none for this platform, aborts the upgrade rather than installing something unverified. Previously the only checks were "the HTTP request succeeded" and "the installed binary runs `--version`", neither of which a tampered or truncated download would fail. The checksum alone does not prove the release pipeline was honest — whoever can replace the binary can replace the checksum beside it — which is what the signed provenance above is for; teaching `upgrade` to verify that automatically is [#1411](https://github.com/phaedrus1992/llmenv/issues/1411). See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#checksum-verification) (#1040)
- llmenv no longer runs a binary out of its working directory when `PATH` has an empty entry — a leading, trailing, or doubled `:`, which `PATH="$MAYBE_UNSET:$PATH"` in a shell profile produces. Two things were wrong. The `mcp-proxy`/`uvx` lookup was a second copy of llmenv's `PATH` resolver that never picked up the guard the engine-detection copy got, so it accepted `./mcp-proxy` and disagreed with what `llmenv doctor` reported for the same binary; there is one resolver now. And every spawn passed a bare program name, which `execvp` re-searches under its own rules — POSIX has it treat an empty entry as the current directory — so the guard was defeated at exec time even where the check was right: `llmenv launch` would run `./claude` and layer the resolved environment (MCP endpoints, tokens) onto it. `launch`, `login`, `setup`'s engine handoff, and the proxy now resolve once and spawn the absolute path, presenting the bare name as `argv[0]` the way a shell does (#1390)
- `llmenv launch`'s mid-session notice socket now checks the connecting peer's uid and rejects anything not running as the same user, a second, independent layer on top of the socket's directory and file already being owner-only: a different user is rejected even if that permission enforcement were somehow bypassed. It does not, and cannot, distinguish one same-user process from another — that gap is a separate, harder problem, tracked as a follow-up rather than claimed as closed here. No new dependency — `tokio::net::UnixStream::peer_cred()` and `rustix::process::geteuid()` were both already in use. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#launch) (#1483)
- `llmenv launch` now generates a per-session shared secret and requires it on every request to the mid-session notice socket, closing the follow-up #1483 named but didn't fix: a uid check alone cannot tell the real engine's descendant from another process — a compromised dependency, another local tool — running as the same user. The secret is 32 random bytes from the OS CSPRNG, hex-encoded into a new `LLMENV_LAUNCH_TOKEN` environment variable the supervised engine (and everything it spawns) inherits alongside `LLMENV_LAUNCH_SOCKET`, and compared in constant time so a mismatch can't be narrowed down one byte at a time by timing. This is a bar-raise, not a hard guarantee: on Linux, `/proc/<pid>/environ` is readable by the same uid by default, so a same-uid attacker who locates `launch`'s pid can still read the token from there. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#launch) (#1484)
- Closes the gap #1484's own shared secret left open: that secret traveled as a plain bearer credential, so anything that could redirect `LLMENV_LAUNCH_SOCKET` to an attacker-controlled socket — a poisoned engine `env` block, a wrapper script — could harvest it the moment a client connected, before the client had any way to know it dialed the wrong endpoint. `launch` and the connecting client now run an HMAC-SHA256 challenge-response before exchanging a request, and the response carrying the notice is itself proofed too, so a relay that faithfully forwards the handshake without ever learning the secret still can't substitute its own text for the real notice. Each of the three proofs is bound to a distinct role label plus both connection nonces, closing a reflection attack an earlier, undifferentiated version of this fix was vulnerable to (opening a second connection to get the server to sign, with zero knowledge of the secret, exactly the value the first connection's request needed) — caught before merge by this repo's own pre-PR security review, not shipped. The secret itself never appears on the wire in either direction. Same known limitation as #1484 — this hardens the socket protocol, not `/proc/<pid>/environ`'s readability by the same uid. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#launch) (#1487)
- Materializing bundle files into an existing materialized folder, and `llmenv upgrade` backing up the running binary before installing a new one, no longer write through a pre-existing symlink at the destination — a plain file copy opens the destination with `O_TRUNC`, which follows a symlink there and overwrites whatever it points at instead of replacing the link. Affected `llmenv export`/`regenerate`'s re-render of bundle content for Claude Code and every other adapter that shares `write_in_place`, plus `upgrade`'s fixed, predictable `.llmenv-upgrade.bak` path. Each copy now lands in a same-directory temp file first, then atomically renames over the destination — POSIX's rename semantics replace the destination entry regardless of what it is, without ever following it (#1422, #1423)
- Extends the fix above to *directory* components, not just the final file: `write_in_place`, the Claude Code adapter's `materialize`, and the opencode adapter's rules-file writer no longer follow a symlinked subdirectory anywhere along a bundle file's relative path. `create_dir_all(parent)` happily resolves through a symlinked intermediate directory, which is a strictly stronger primitive than the leaf-only bug — write content into any directory the invoking user can write, under a name of the attacker's choosing — so all three now walk each directory component via `openat`-relative descent (the same primitive `llmenv prune`'s stranded-transcript cleanup already uses) instead of resolving the whole path at once. `write_owner_only` itself still has a related, separate gap at the leaf — tracked in [#1429](https://github.com/phaedrus1992/llmenv/issues/1429) since it's used far more broadly than these three call sites (#1427)
- `write_owner_only` — the single most widely-used config/state writer, called from every adapter for `settings.json`, `AGENTS.md`/`CLAUDE.md`, hook JSON, and more — no longer writes through a pre-existing symlink at its destination. Same root cause as the two entries above (`.create(true).truncate(true)` follows a symlink and truncates its target). Now shares `write_owner_only_atomic`'s temp-file-plus-`rename` mechanism instead of a direct exclusive-create, since `rename`'s replace-regardless-of-what's-there semantics close the gap without a retry loop that doesn't scale under real concurrent writers to the same path (#1429)
- The session-log JSONL sink no longer appends through a pre-existing symlink at its destination — the same class of gap as the entries above, but append-mode can't simply replace the destination the way the others do (that would discard the log history an append is meant to preserve), so it's refused outright instead via a new shared check. The MCP proxy's own log writer already had this check; it's now shared rather than duplicated (#1431)
- Codex's cached credential (`auth.json`) no longer sits in freed-but-unscrubbed heap memory after a capture. The read that pulls it into memory used a plain `Vec<u8>`, dropped without zeroing; it's now a `Zeroizing<Vec<u8>>`, scrubbed on drop. The JSON well-formedness check right after that same read had the identical problem one line later — parsing into a `serde_json::Value` copies the token into another unscrubbed buffer — closed with a validity check that confirms the JSON parses without keeping any of it around (#1456)
- The Claude Code auth cache (`.claude.json`'s identity block and `.credentials.json`'s OAuth token) gets the same memory-hygiene treatment as Codex's `auth.json` above, across every read and write path that touches it — including the macOS keychain, the default backend on that platform, whose token used to pass through an unscrubbed `String` conversion (#1469)
- `features.launch_proxy`'s local HTTP proxy now requires a per-session peer-auth token on every request, the same gap #1483/#1484 closed for the mid-session notice socket: loopback-only binding blocks off-host access but not a different local user on the same host, once the proxy's port is discoverable (the engine's own environment, `/proc/<pid>/environ`, `lsof`). The token is injected via `ANTHROPIC_CUSTOM_HEADERS` — appended to any value already set there, never overwriting it — so Claude Code sends it as a header on every request with no client-side change of its own; a missing or wrong token gets `401`, compared in constant time, and the header itself is stripped before the request reaches the real upstream. Unlike the notice socket's HMAC challenge-response, this is a static bearer token: `ANTHROPIC_CUSTOM_HEADERS` carries a fixed value for the whole session, so there's no per-request handshake to layer on top. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#api-proxy-featureslaunch_proxy) (#1632)
- llmenv's own published default sandbox image (`ghcr.io/phaedrus1992/llmenv-sandbox`, #1653) is now pinned by content digest instead of the mutable `:v1` tag. A mutable tag let anyone able to push to `main`/`release/*` and trigger `sandbox-image.yml` — or anyone who compromised GHCR push credentials — silently repoint what every sandboxed launch with no `features.sandbox.image` configured would pull next. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1703)
- `docker/sandbox/Dockerfile`'s base image is now pinned by content digest instead of the mutable `debian:bookworm-slim` tag, closing the same class of gap as the entry above one layer deeper: a Debian security update or a registry-side swap could otherwise change what the published sandbox image builds from with no corresponding change in this repo (#1704)
- Sandbox mode's per-launch temp files (the resolved `--env-file`, and the patched `.claude.json` overlay used to reach a loopback ICM server from inside the container) no longer sit in the shared OS temp dir. Each file was already owner-only, but the directory itself was shared and world-writable, and a launch that crashed before cleanup left its file there indefinitely; both now live under an owner-only subdirectory of llmenv's own state dir, swept on the next sandboxed launch of anything left by a prior process that's no longer running — not by age, since the patched `.claude.json` overlay stays bind-mounted for a session's whole lifetime and aging it out would delete a live session's mount source out from under it. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1705)
- `.github/workflows/sandbox-image.yml` now runs a Trivy vulnerability scan against the published sandbox image and fails the build on a HIGH- or CRITICAL-severity finding. A finding is suppressed only through a reviewed entry in the new `docker/sandbox/.trivyignore`, never a blanket severity drop. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1721)
- The published sandbox image now carries an SPDX SBOM, attached alongside the build-provenance attestation the workflow already produced — inspectable with `docker buildx imagetools inspect` or `gh attestation verify` the same way the provenance attestation is. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1722)
- The published sandbox image is now signed with keyless cosign (Sigstore, using the publishing workflow's own GitHub Actions OIDC identity — no key material to manage), so a consumer can verify the image's origin independent of the attestations above, the same way release binaries are already verifiable with `slsa-verifier` (#1412). See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1723)
- `DEFAULT_SANDBOX_IMAGE`'s digest pin (#1703) is now tracked by a Renovate custom manager, closing the gap the digest pin itself opened: nothing previously noticed when a Dockerfile base-image bump, or a manual rebuild, republished the same tag under a new digest. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1725)
- `llmenv launch --container` now verifies a pulled sandbox image's build-provenance attestation with `gh attestation verify --signer-workflow` before running it, and refuses to run an image that fails verification — only for llmenv's own published sandbox image; a `features.sandbox.image` override to any other image skips the check, since that image was never attested by this repo. A machine with no `gh` (GitHub CLI) installed, no network path to GitHub, or one that reaches GitHub but gets an inconclusive answer (rate limiting, a registry/API outage), still launches — verification is skipped with a one-line stderr notice rather than blocking, since only a `gh` that reached a definitive answer and reported a failure is treated as a real signal. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1719)
- `.github/workflows/sandbox-image.yml`'s Trivy scan now gates publishing instead of running after the fact, and covers both platforms the image builds for. Previously `docker/build-push-action` pushed the image under its `vN`/`sha-<short>` tags before Trivy ran, so a HIGH/CRITICAL-vulnerable image was briefly pullable under those tags before the workflow failed — and the scan only ever checked the CI runner's own platform (`linux/amd64`), never `linux/arm64`, despite the image being multi-arch. Each platform is now built and pushed to GHCR by digest only, scanned directly, and merged into the release tags — with no rebuild — only once every platform has passed. The job that runs the scan also no longer holds Sigstore-signing/attestation privilege; that stays isolated to the job that runs after the scan gate. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1732, #1733)
- `llmenv launch` warns on stderr when sandbox mode is active and a Crush or opencode provider's materialized `api_key` looks like a literal secret rather than a `"$VAR_NAME"` env-var reference — the same class of gap #1669 already covers for a credential-shaped environment variable, just for a value sitting in the MCP-config file #1698's mount now exposes to the container instead. Claude Code has no `model_providers` concept, and Codex doesn't render `api_key` into its own config yet, so neither is affected today. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#sandbox-featuressandbox) (#1764)

## Version 3.x

## [Unreleased] - ReleaseDate

### Added

- `post_materialize` runs your own commands after llmenv writes an engine config folder, so a tool can add its hooks. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#post_materialize). ([#4502](https://github.com/phaedrus1992/llmenv/issues/4502))
- A memory store of the agent that cannot reach the server is saved, and llmenv stores it later. ([#2804](https://github.com/phaedrus1992/llmenv/issues/2804))
- When the memory server gives no answer at session start, llmenv now sends a saved copy of the last good memories and says how old it is. `recall_cache_max_age_hours` sets the age limit, 24 by default. ([#4593](https://github.com/phaedrus1992/llmenv/issues/4593))
- `features.memory[].session_start_budget_secs` and `turn_start_budget_secs` set the time budgets of the memory recalls, for a slow memory server. ([#4038](https://github.com/phaedrus1992/llmenv/issues/4038))
- A `plugin-collection` entry can pin one plugin to a major version, an exact version, or a commit, such as `applied-ai:nbl-dev@5`. See [Pin a plugin version](https://phaedrus1992.github.io/llmenv/docs/plugins#pin-a-plugin-version). [#4483]
- `llmenv doctor` warns when Claude Code 2.1.347 or later does not read `~/.claude/CLAUDE.md` or `~/.claude/rules` in a llmenv session. See [Claude Code instructions in your home folder](https://phaedrus1992.github.io/llmenv/docs/engines#claude-code-home-instructions). [#4437]
- The `doctor` transcript warnings name `icm transcript prune`, which icm 0.11.12 adds. [#4671]
- `llmenv plugin-sync` warns when a plugin crosses a major version, the next agent session gets the same warning, and `llmenv status plugins` shows the version of each plugin. [#4483]
- `llmenv memory consolidate <topic>` merges the old memories of a large topic into a few summaries. It shows the summaries first, writes a backup file before `--apply` changes anything, and `--restore` brings the memories back. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#memory). [feat:memory] [#4410]
- `features.memory[].prune_after` sets how old a memory must be before `llmenv memory prune` deletes it, and `--all-projects` prunes every project. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#memory-prune). [feat:memory] [#3420]
- `llmenv doctor` warns when ICM holds too many transcript messages, when its oldest transcript shows that the cleanup job does not run, and when a topic holds more than 100 memories. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp#icm-growth). [feat:doctor] [#4410] [#3892]
- Add `llmenv drain`, which records the whole queue of transcript events now and prints the progress, not 50 events at a time. It stops when a record fails, except a record on its third failure, which it removes with a notice. It exits with an error when records stay queued, records are lost or removed with no write, job files cannot be read or removed, or the queue cannot be counted, and it exits at once, with 0, when another drain holds the lock. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#drain). [feat:cli] [#4495]

### Changed

- The session log no longer records the old file of an edit or image data, and a long record stays valid JSON. ([#2908](https://github.com/phaedrus1992/llmenv/issues/2908))
- Tool events that follow each other become one transcript record of 16 KB at most, so llmenv writes far fewer records to the memory server. ([#4183](https://github.com/phaedrus1992/llmenv/issues/4183))
- Transcript records now go through a queue on disk, with one background sender, so a slow or dead memory server no longer delays or fails a hook, and events wait on disk for up to 7 days, 1 GB at most, through an outage. The agent gets one notice each hour while they wait, and `llmenv doctor` shows them. `session_log.transcript.queue` has no effect. See [Transcript queue](https://phaedrus1992.github.io/llmenv/docs/mcp#transcript-queue). ([#4493](https://github.com/phaedrus1992/llmenv/issues/4493), [#4341](https://github.com/phaedrus1992/llmenv/issues/4341), [#4469](https://github.com/phaedrus1992/llmenv/issues/4469))
- The memory recall of a prompt or a new subagent sends a query of 200 characters at most, so it takes about half the time. ([#4412](https://github.com/phaedrus1992/llmenv/issues/4412), [#4195](https://github.com/phaedrus1992/llmenv/issues/4195))
- A task that you add while another task of the session is in progress is now its sub-task, so a nested skill step does not wait behind its parent. A refused `task session finish` names the open sub-tasks of done tasks. ([#2902](https://github.com/phaedrus1992/llmenv/issues/2902))
- `llmenv export` does not set `TMPDIR`, `TMP`, or `TEMP` now, so your shell keeps its own temp folder. It sets `LLMENV_TMPDIR`, Claude Code, Crush, and the shells of opencode use that folder. It also unsets a value that an earlier llmenv left in your shell. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines). [feat:export] [#4260]
- `llmenv memory prune` deletes by age. It takes only `low` and `medium` memories that are older than `prune_after`, that have an ICM weight below 0.1, and that are not in a shared topic, and it writes a backup file first. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#memory-prune). [feat:memory] [#3420]
- `auto_prune: true` needs `prune_after`, and it runs one time each day for a project. Without the key it deletes nothing and names the key. After a delete it prints the command that brings the memories back. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#memory-prune). [feat:memory] [#3420]

### Fixed

- `capabilities.features` of `config.yaml` now gets the same checks as `features`. ([#4781](https://github.com/phaedrus1992/llmenv/issues/4781))
- opencode now starts a plugin MCP server in the working folder that the plugin names. ([#4758](https://github.com/phaedrus1992/llmenv/issues/4758))
- A slow or failing memory server now gives one notice in a session, and one when it works again, not one on every hook. ([#4648](https://github.com/phaedrus1992/llmenv/issues/4648))
- `llmenv drain` no longer prints an empty queue when another process removes a stuck job file during the run, and a resumed job keeps a change that it made just before. ([#4640](https://github.com/phaedrus1992/llmenv/issues/4640))
- `llmenv drain` no longer reports an empty queue when a damaged record file with an unusual name stays. ([#4642](https://github.com/phaedrus1992/llmenv/issues/4642))
- `llmenv drain` now names the jobs that it cannot check, with a fix, and the job lock cleanup logs the files that it cannot read. ([#4655](https://github.com/phaedrus1992/llmenv/issues/4655))
- A second corrupt `settings.json` no longer replaces the saved copy of the first. ([#4643](https://github.com/phaedrus1992/llmenv/issues/4643))
- A busy idempotency lock no longer gives the agent a notice that needs no action. ([#4649](https://github.com/phaedrus1992/llmenv/issues/4649))
- `features.context_mode` in a `bundle.yaml` now adds the context-mode plugin. ([#4786](https://github.com/phaedrus1992/llmenv/issues/4786))
- The session start keeps reporting an unreadable temp folder after `lsof` fails. ([#4794](https://github.com/phaedrus1992/llmenv/issues/4794))
- A background job no longer waits without limit for a suspended process, or names a finished process as hung. A queue drainer that cannot start now gives a notice. ([#4656](https://github.com/phaedrus1992/llmenv/issues/4656), [#4646](https://github.com/phaedrus1992/llmenv/issues/4646))
- A finished background job can no longer come back and run a second time. ([#4646](https://github.com/phaedrus1992/llmenv/issues/4646))
- A queued job that another llmenv process finished is no longer reported as a lost record. ([#4666](https://github.com/phaedrus1992/llmenv/issues/4666))
- The shell hook no longer exports on every prompt after you leave a project. ([#4685](https://github.com/phaedrus1992/llmenv/issues/4685))
- The stale temp hint, `doctor`, and the cleanup now cover both temp folders, and an error in one no longer hides the other. ([#4668](https://github.com/phaedrus1992/llmenv/issues/4668))
- A session start during `llmenv plugin-sync` no longer loses the new plugin versions or a warning. ([#4690](https://github.com/phaedrus1992/llmenv/issues/4690))
- A resume no longer removes the job of a slow consolidation whose folder you deleted. ([#4699](https://github.com/phaedrus1992/llmenv/issues/4699))
- A `native.claude_code.modelSettings` that is not a map of maps is now an error that names the key. llmenv could not remove such a value later. ([#4787](https://github.com/phaedrus1992/llmenv/issues/4787))
- opencode now gets the MCP servers of your plugins, and hook matchers match their tools. llmenv read a file that no plugin ships. ([#4758](https://github.com/phaedrus1992/llmenv/issues/4758))
- A `modelSettings` entry that you drop from `native.claude_code` now leaves `settings.json`. ([#4774](https://github.com/phaedrus1992/llmenv/issues/4774))
- `capabilities.features.context_mode` in `config.yaml` now adds the context-mode plugin. ([#4782](https://github.com/phaedrus1992/llmenv/issues/4782))
- `doctor` reports an orphan `codebase_memory` entry one time, and counts its tags as used. ([#4784](https://github.com/phaedrus1992/llmenv/issues/4784))
- The `memory` and `codebase_memory` entries of `capabilities.features` in `config.yaml` now work when no bundle is active, and the hooks, the statusline, and `doctor` read them. The `read_once`, `repeat_detect`, `slippage`, `task_tracker`, and `cd_guard` settings there also apply with no bundle. ([#4781](https://github.com/phaedrus1992/llmenv/issues/4781), [#4783](https://github.com/phaedrus1992/llmenv/issues/4783))
- Hooks, `mcp-ls`, the statusline, and `doctor` also know the hosts of `capabilities.host`. ([#4776](https://github.com/phaedrus1992/llmenv/issues/4776))

- A memory entry can name a host of `capabilities.host` or of the top-level `host:` table on every path. ([#4773](https://github.com/phaedrus1992/llmenv/issues/4773))
- A key that you remove from `native.claude_code` now also leaves an existing `settings.json`, so a weaker sandbox setting does not stay in force. A key from before this release must be removed by hand one time, and llmenv names a `sandbox` key in that state. ([#4700](https://github.com/phaedrus1992/llmenv/issues/4700))
- A memory entry of a bundle can name a host of the top-level `host:` table of `config.yaml`. ([#4746](https://github.com/phaedrus1992/llmenv/issues/4746))
- opencode gets the MCP servers of a plugin also when your own config declares no server. ([#4672](https://github.com/phaedrus1992/llmenv/issues/4672))
- A background job that cannot write its notices is no longer silent: the next hook tells the agent. ([#3634](https://github.com/phaedrus1992/llmenv/issues/3634))
- A scope recall that the circuit breaker skipped now runs again on a later prompt, not only at the next session start. ([#4593](https://github.com/phaedrus1992/llmenv/issues/4593))
- The ICM permission tiers name `icm_memoir_set_ontology` and `icm_memoir_unlink`, so they follow the ICM permission policy, and both ask first. ([#2763](https://github.com/phaedrus1992/llmenv/issues/2763))
- The transcript drain removes a queued job file that is a link to no file, logs a record with no readable event time, and no longer removes a job that cannot run while a record process holds it. ([#4641](https://github.com/phaedrus1992/llmenv/issues/4641))
- A failed write of the record of `env` names now reaches the agent, and the empty `LLMENV_TMPDIR` notice says how to export again. ([#4669](https://github.com/phaedrus1992/llmenv/issues/4669))
- The temp folder stays under a custom `LLMENV_STATE_DIR` after `llmenv export`. A later run in that shell moved it to the default state folder. `llmenv clean` also no longer follows a `tmp` folder that is a link. [fix:export] [#4667]
- Skip the per-prompt memory recall for messages that the engine sends itself, such as a finished background task or a subagent reply. The recall searched for task ids and file paths, so it added noise and load on the memory server. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration). [fix:hooks] [#4647]
- Read the memories again in `llmenv memory list`, `diff`, and `prune`. ICM 0.11 answers the blank query that they sent with nothing, so all three saw an empty store. They now read one topic at a time and say which memories ICM did not return. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#memory). [fix:memory] [#4621]
- Read the memories again in the consolidation at session end, which sent the same blank query and so never ran with ICM 0.11. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#post-session-consolidation). [fix:memory] [#4621]
- Say that a folder listing at or below the top folder stopped, when a content scope walk gets an error that does not name the folder. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#scope). [fix:scope] [#4594]
- Treat a content scope as unknown, not as "no match", when the walk cannot read an entry at the depth limit of the scope. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#scope). [fix:scope] [#4594] [#4595]
- Name macOS Local Network privacy when a memory server connect fails with `No route to host`, and add a `Local Network:` check to `llmenv doctor`. A failed transcript start waits 10 minutes before the next try, so the Stop hook no longer reports it every turn. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#no-route-to-host-from-the-memory-server-on-macos). [fix:hook] [#4456]
- End a queued transcript record that a slow memory server held for more than 1 day: it counts one failed attempt in each hour and ends after 3. `llmenv doctor` shows a waiting record as info and marks a job with no attempts left as failed. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#background-work-that-did-not-finish). [fix:hook] [#4446]
- Redact known secret forms before the session log write, in tool input and output, prompts, notifications, assistant messages, and trace-level hook output. Redaction is best-effort. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#secret-redaction). [fix:hook] [#4296]
- Warn in `llmenv regenerate` and `llmenv doctor` when a top-level `mcp:` entry has `when:` tags that only a project sets, because such an entry is never active. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#mcp). [fix:mcp] [#4458]
- Treat link-local addresses (`fe80::/10`, `169.254.0.0/16`) as the local network, so `llmenv doctor` no longer calls an `fe80::` memory host public, and cleartext `http://` to one is allowed. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp#security-considerations). [fix:doctor] [#4457]
- Drop a queued transcript record after its third failed attempt, not its second. The drop reason and the docs already said three. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#background-work-that-did-not-finish). [fix:session-log] [#4467]
- Keep a queued transcript job when its file fails to read for a passing reason, such as too many open files. The drain skips the file, reports it, exits with an error, and reads it again on the next run. Before, it deleted the job as corrupt and lost the record. A job with bad content is still removed with a notice, and a checkpoint of another job kind stays, as another llmenv version may write one. [fix:session-log] [#4558]
- Give each background job the absolute state folder in `LLMENV_STATE_DIR`. A relative `LLMENV_STATE_DIR` named another folder once a job moved into its project folder, so the job could not find its queue or checkpoint. [fix:hook] [#4557]
- Refuse to signal a process group that belongs to another process when the MCP text probe stops a server, and read the `claude -p` pipes before the consolidation timeout reaps its child, so a reused pid cannot hit an unrelated group. [fix:mcp] [#4278]

## [3.15.0] - 2026-12-11

3.15.0 adds a guard against scratch files under `/tmp`, a report of permission prompts, and many fixes for background jobs and a slow memory server.
It also makes config validation stricter, so a few configs that loaded before now stop with an error that names the key.

**Breaking changes.**
A config with an MCP server key that its transport drops, or with an unknown key on a hook or handler, no longer loads, and the error names the key (#4228, #3931).
An MCP or LSP `env` value for Crush is escaped, so a `$VAR` in it stays literal (#2989).

**Tmp guard.**
A tool call that writes under `/tmp`, `/var/tmp`, or `/dev/shm` is denied, and the message names `$TMPDIR` (#4045, #4061, #4062, #4057).
The guard reads nested shells, launchers such as `trap`, `su -c`, and `ssh`, comments, and heredocs (#4353).

**Permissions.**
llmenv renders allow rules for its skill scripts, its content folders, and its own `llmenv` commands (#4258, #4286).
`llmenv permissions suggest` reports the calls that prompted or were refused, and it proposes a narrow rule where one is safe (#4286).
Three new `capabilities.permissions` booleans render the Claude Code settings of the same name (#3738, #3356).

**Tasks.**
`llmenv task` takes several items in one call, and `done --next` starts the next queued task (#3901).
`cache.task_retention` closes tasks and sessions that nobody updates, and an abandoned session keeps its tasks (#4253).

**Memory server and background jobs.**
A write breaker and a recall breaker keep a slow memory server from losing transcripts or stalling hooks (#4338, #3896, #3899, #4023, #4022).
Detached jobs lock their checkpoints, give one notice for many failures, and name the part that failed (#4040, #3913, #4217, #4233, #4182).
`llmenv doctor --replay-jobs` runs the jobs that gave up again (#4266).

**Config validation.**
`llmenv validate` and `llmenv doctor` warn about an unknown key in a config section and about an MCP server key that its transport drops (#4228).
`llmenv doctor` and `llmenv export` warn when a permission setting that only Claude Code applies is set and opencode or Crush is active (#4270, #3738).

**Cache and clean.**
`state/tmp` has its own retention, `cache.tmp_retention_hours`, and `llmenv clean --tmp-older-than` sets it for one run (#4046).
A file or folder that is unreadable, or stamped far in the future, no longer keeps a whole tree for ever (#4227, #4132, #4200, #4238, #4225).

### Added

- Add `llmenv consolidate --dry-run --input <file.jsonl>`, which runs the consolidation prompt and backend on fixed summaries and prints one JSON result for each case, with no ICM recall or store. It lets an eval measure the model, the output cap and the timeout. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#consolidate). [feat:cli] [#4306]
- Warn in `llmenv validate` and `llmenv doctor` about an MCP server that sets a key its transport drops: `command`, `args`, or `env` on an `http` or `sse` server, and `url` or `headers` on a stdio server. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#validate). [feat:config] [#4228]
- Warn in `llmenv validate` and `llmenv doctor` about a key inside a config section that llmenv does not read, with its path, such as `mcp[0].timeoutt`. Before, only a top-level typo was reported. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#validate). [feat:config] [#4228]
- Add `cache.task_retention` and a task step in `llmenv clean`. A task or a session with no update past its limit (`wip_hours` 72, `waiting_hours` 168, `open_hours` 336, `session_hours` 336, each `null` for never) is closed: a task is abandoned and keeps its file, and a session is finished. A task with no session is abandoned at once. `--dry-run` lists each item with its rule, and `llmenv doctor` warns with the count. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#cache). [feat:task] [#4253]
- Render permission rules that hold in accept mode and in auto mode for what llmenv puts in place: one `Bash` rule by absolute path for each skill script, `Read` rules for the rendered content folders, the marketplaces and the plugin payloads, and an `autoMode` object for the user settings. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#capabilities). [feat:adapter] [#4258]
- Warn in `llmenv doctor` and `llmenv export` when `capabilities.permissions.default_mode` is set and opencode or Crush is active, because only Claude Code applies it. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines). [feat:config] [#4270]
- Add `llmenv doctor --replay-jobs`, which sets the attempt count of each background job that gave up back to zero, so the next session starts run it again. The give-up notice names the command. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#background-work-that-did-not-finish). [feat:hook] [#4266]
- Add batch forms to `llmenv task`: `add`, `start`, and `done` take several arguments, and `done --next` closes a task and starts the next queued one. A failed batch says which items finished and which did not run. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [feat:task] [#3901]
- Add `capabilities.permissions.deny_instead_of_prompting`, `block_writes_outside_working_directories`, and `block_reads_outside_working_directories`. They render the three Claude Code `permissions` booleans of the same name. `llmenv doctor` and `llmenv export` warn when one is set and opencode or Crush is also active, because only Claude Code applies them. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#capabilities). [feat:config] [#3738] [#3356]
- Warn a Crush write that targets the managed cache, as Claude Code and opencode already do: the adapter registers `config-guard --engine crush`. See [the engines page](https://phaedrus1992.github.io/llmenv/docs/engines). [feat:crush] [#4211]
- Deny more `/tmp` writes in the tmp-guard hook: the command of a `find -exec` action, the file operands of `sed -i`, the folder of `git worktree add`, an ANSI-C quoted path, a path built from a variable that the command sets or the environment holds, and a relative path after a `cd` into a temp root. A path that still holds an unknown variable is denied with its name. See [the tmp-guard command](https://phaedrus1992.github.io/llmenv/docs/commands#tmp-guard). [feat:hook] [#4061]
- Block every `Bash`, `Monitor`, `Write`, `Edit`, `MultiEdit`, and `NotebookEdit` call when the tmp guard cannot start, on Claude Code 2.1.295 and later: the guard now sets `onFailure: block`. A broken `llmenv` binary blocks those calls until it is fixed. Crush keeps its fail-open behavior. See [the tmp-guard command](https://phaedrus1992.github.io/llmenv/docs/commands#tmp-guard). [feat:hook] [#4062]
- Skip memory recall for five minutes after three failed recall calls in a row, and print one notice, instead of waiting out a timeout on every hook. [feat:hook] [#3896]
- Add `failure_recall: false` on a `features.memory` entry to skip the memory recall after a failed tool call. The error is still recorded. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresmemory). [feat:memory] [#3897]

- Keep a `state/tmp` entry for its own time, set by `cache.tmp_retention_hours` (default 168). `cache_retention_hours` no longer changes its time, but a `null` `cache_retention_hours` still turns the sweep off. Add `llmenv clean --tmp-older-than <duration>` to set the time for one run, and show the age of each entry in `--dry-run`. See [the clean command](https://phaedrus1992.github.io/llmenv/docs/commands). [feat:doctor] [#4046]

- Deny a Bash, Monitor, Write, Edit, MultiEdit, or NotebookEdit call that writes under `/tmp`, `/var/tmp`, or `/dev/shm`, and name `$TMPDIR` as the fix, in every Claude Code, opencode, and Crush session. A read of `/tmp` is allowed. The new `llmenv tmp-guard` command does it. It reads the commands of nested shells, of launchers such as `trap`, `su -c`, and `ssh`, and of text piped to a shell, and it skips comments and heredoc bodies. See [the tmp-guard command](https://phaedrus1992.github.io/llmenv/docs/commands#tmp-guard). [feat:hook] [#4045]
- Warn in `llmenv doctor` when `CLAUDE_CONFIG_DIR` is set and Claude Code is older than 2.1.334, because `/memory` and `/statusline` ignore the variable before that release. An unreadable Claude Code version gives an info line, not a warning. [fix:doctor] [#4188]
- Add `session_log.transcript.queue: true` to write transcript records to a local queue and record them with one detached drainer, paced, instead of one detached process for each event. A failed record stays queued. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#session_log). [feat:mcp] [#4035]
- Record the Claude Code `PermissionRequest` and `PermissionDenied` events in the session log: the tool, the permission mode, the outcome, and the program of a command (with its subcommand or script path for a known program) or the path of a file tool, never the other arguments. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#hook-run). [feat:hook] [#4286]
- Add `llmenv permissions suggest`, a read-only report of the calls that prompted or were refused, grouped by rule shape, with a narrow rule proposed where one is safe. llmenv never writes the rule. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#permissions). [feat:hook] [#4286]
- Render an exact `Bash` allow rule for each `llmenv` command that an agent runs by itself: `task`, `doctor`, `doctor --replay-jobs`, `regenerate`, and `permissions suggest`. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#capabilities). [feat:hook] [#4286]

### Changed

- **BREAKING:** Escape the Crush MCP and LSP `env` values, as the top-level `env` already does, so a `$(...)` in a bundle value no longer runs when Crush starts. An MCP `env` value that relied on `$VAR` expansion now stays literal. [fix:crush] [#2989]
- Lead the idle task reminder with `llmenv task wait` when the last message ends with a question to the user, and with `llmenv task start` otherwise. [feat:task] [#2473]
- Share the MCP session id between hook processes for 10 minutes, so a hook no longer sends an `initialize` request before each call to the memory server. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp). [perf:mcp] [#2909]

### Fixed

- Stop a slow memory server from losing transcripts. A write breaker skips memory writes for five minutes after three slow calls in a row. It covers the transcript record, the web memory store, and the consolidation store. A queued record or store that fails on a timeout or a refused connection keeps its attempts, so an outage no longer drops it after three tries. A job that is older than seven days is still dropped. A session start now starts the one transcript drain, not up to 20 record processes. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp#write-breaker). [fix:hook] [#4338]
- Name the cause when `claude -p` fails during consolidation and prints nothing on stderr, and name the cause when its output is not UTF-8 or its input cannot be written. Before, the notice held an empty reason. [fix:consolidation] [#4306]
- Move `serde` from the yanked 1.0.229 to 1.0.230, so `cargo install --locked` no longer warns about a yanked crate. [fix:deps] [#4301]
- Close a task that was never started with `task done` when its start would be accepted, instead of refusing it, so an agent that did the work does not need `--force`. A task behind another task is still refused, and the error names that task and the call to run again. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#4253]
- Mark the unfinished tasks of an abandoned session with `abandoned_at` and keep their session, instead of removing the session tag, so `session finish --abandon-open` and `session start --replace` no longer leave tasks with no session. `task ls` hides an abandoned task, and `task ls --abandoned` lists it. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#4253]
- Store the bare ICM session id for a transcript. Before, the `ok:` prefix of ICM's reply was stored with it, so every record failed. A transcript that ICM no longer holds now loses its link and gives the agent one notice, so its records stop failing; the next session start creates a new transcript. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#the-agent-sees-an-llmenv-notice). [fix:hook] [#4304]
- Name the memory server as the cause when a session log record is not accepted, and show that notice once for each session and failure kind until a record succeeds, not on every hook event. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#the-agent-sees-an-llmenv-notice). [fix:hook] [#4295]
- Read the account id of `oauthAccount` from `accountUuid`, which Claude Code 2.1.339 writes, as well as `id`, so `llmenv login` and the auth cache work with the new build. The error for a block with no id now says so. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#llmenv-login-says-no-oauthaccount-was-found-changed-in-v3150). [fix:auth] [#3997]
- Give every engine the same `TMPDIR`, `TMP`, and `TEMP`, the `state/tmp` folder that `llmenv clean` sweeps. Before, `llmenv export` printed one folder for each engine, and a Claude Code session could get the folder of opencode. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines). [fix:export] [#4260]
- Count a `task done` close as done when its `--other-session` audit note fails to save, so a batch goes on, `--next` still starts the next task, and a retry no longer meets "already done". See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#4273]
- Make `llmenv doctor --restart-memory-proxy` wait 30 seconds for the proxy to exit, then send SIGKILL to the proxy and its process group, so a restart under load no longer leaves the memory server down. See [the doctor command](https://phaedrus1992.github.io/llmenv/docs/commands#doctor). [fix:mcp] [#4265]
- Age a rotated session log, a hook state file, and the throttle cache file from their change time when their modification time is more than 30 days ahead, so one such stamp no longer keeps the file for ever or repeats a clock-skew notice. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#clean). [fix:cache] [#4227]
- Name the fix in the session-start refusal for a session whose `last_activity` is unreadable: `--resume <id>` writes a new value. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#4230]
- Skip a bundle subfolder that cannot be read, with one notice that names the folder, and merge the other files. One locked subfolder no longer stops the whole merge. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#bundle). [fix:merge] [#4239]
- Name the unreadable folders in the content scope warning, with the error of each, and show the warning once a day for each set of folders, not on every tool call. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#scope). [fix:scope] [#4254]
- Stop a dry run of `llmenv clean`, and the cache summary of `llmenv doctor`, from setting an unreadable cache or `state/tmp` folder to `0700`. They report the folder as unreadable and change nothing. A real clean still sets it. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#clean). [fix:cache] [#4238]
- **BREAKING:** Reject an MCP server key that its transport drops: `url` on a `stdio` server, and `command`, `args`, or `env` on an `http` or `sse` server. A config with such a key stops loading until you remove it. Also carry the `timeout` of a plugin `hooks.json` hook to opencode, which used the default before. See [the MCP page](https://phaedrus1992.github.io/llmenv/docs/mcp#server-kinds). [fix:config] [#4228]
- Keep error text out of the notices that a detached job spools, and name the part that failed in each: the consolidation recall and model call, the transcript drain, the checkpoint writes, the code index job and its result file, and the jobs that gave up. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#notices-from-detached-jobs). [fix:hook] [#4233]
- Set an unreadable code index folder, and an unreadable `claude-<uid>` folder in `state/tmp`, to `0700` before the cleanup lists it, as the cache and `state/tmp` roots already were, so one such folder no longer keeps every index unit or temp entry in it. See [the commands page](https://phaedrus1992.github.io/llmenv/docs/commands). [fix:cache] [#4225]
- Give one notice for a pass whose items fail in the same way, with the count and the first item, instead of one notice for each item: the state folder clean-up, the read of the tasks folder, the queued transcript files that cannot be read, the memory actions of a hook, and the global topics of a turn. The log still lists each item. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#the-agent-sees-an-llmenv-notice). [fix:hook] [#4226]
- Write a hook once in the opencode hook table when a config hook, a plugin `hooks.json` hook, or a built-in hook runs the same command on the same event and matcher. The first entry decides the timeout, and a fail-closed entry keeps the kept one fail closed. See [the engines page](https://phaedrus1992.github.io/llmenv/docs/engines). [fix:adapter] [#4234]
- Age a file that is judged alone, such as one at the top of `state/tmp`, a staging folder of the cache, and each file of a code index unit, from its change time when its modification time is more than 30 days ahead, so one file stamped years ahead no longer keeps a temp file or an index for ever. A file whose change time is that far ahead too is kept, and a time less than 30 days ahead is still kept. See [the commands page](https://phaedrus1992.github.io/llmenv/docs/commands). [fix:cache] [#4227]
- Stop the transcript drain from sending a queued session log record that a record job is already sending, which wrote one transcript record twice. The drain takes the lock of the checkpoint and leaves a held job alone. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#background-work-that-did-not-finish). [fix:hook] [#4231]
- Stop a session start from writing back the checkpoint of a background job that finished while the resume ran, which made a later session run the finished job again, and leave a job alone that still holds its lock. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#background-work-that-did-not-finish). [fix:hook] [#4232]
- Write a hook once when a `native_hooks` entry repeats a rendered hook with another `timeout`, `onFailure`, or `name`: the entry from `native_hooks` replaces the rendered one on Claude Code and on Crush, and keeps `onFailure: block`, so the hook no longer runs twice. See [the engines page](https://phaedrus1992.github.io/llmenv/docs/engines). [fix:adapter] [#4218]
- Name the part that failed in the fix of five background notices, and keep the error text out of the notices that other projects read: the consolidation run now names the config, the lock, the runtime, or the run, the checkpoint steps name the state folder, the index job without a wrapper names the missing part, and a queued record that could not finish names the memory server and the state folder. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#notices-from-detached-jobs). [fix:hook] [#4217]
- Stop a second store job, record job, or consolidation job while the first runs. The store and record jobs lock a file beside their checkpoint, so a restart does not run beside a slow job, and the consolidation job locks one file for its project, so two sessions that end in one project run one consolidation at a time. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#background-work-that-did-not-finish). [fix:hook] [#4040] [#3913]
- Leave the output folders of tools out of a skill copy: `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.hypothesis`, `.coverage`, and `.tmp`. They no longer reach the adapter caches, count as owned files, or change the cache key. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#skills). [fix:adapter] [#4198]
- Heal a task or session timestamp that is not RFC 3339, or is more than an hour ahead of the clock, and no longer refuse the file. A reader takes the time of the file, with one notice that names the file, the field, the bad value, and the new value, and the next write of the file saves it. A read that only reads does not write the record, and the notice shows once for each bad value, across runs. A task that a bad timestamp blocked can be changed again. `strip_unsafe_chars` also removes tag characters, line and paragraph separators, the soft hyphen, the variation selectors, and six invisible fillers from text that llmenv prints back. See [the task commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#3910] [#4229]
- Deny a Crush `download`, `lsp_replace_symbol`, or `lsp_rename` call that writes into `/tmp`, which the tmp guard did not read, and resolve a relative Crush path against the session's working folder. See [the tmp-guard command](https://phaedrus1992.github.io/llmenv/docs/commands#tmp-guard). [fix:hook] [#4057]
- Name the memory server, not `session_log.file.path`, in the notice of a transcript record that fails on the memory call, because a record job writes to the transcript only. A record that cannot start, cannot read its input, or cannot load the config names the installation, the config, and the state folder instead. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#the-agent-sees-an-llmenv-notice). [fix:hook] [#4216]
- Refuse `llmenv doctor --restart-memory-proxy` together with `--gc`, `--all`, or `--probe-mcp`, and name the conflict, instead of restarting the proxy and silently dropping the requested checks. See [the doctor command](https://phaedrus1992.github.io/llmenv/docs/commands#doctor). [fix:cli] [#4212]
- Refuse `llmenv completions --force` without `--install` or `--dir`, and name the fix, instead of printing the script and dropping the flag. [fix:cli] [#4212]
- Show a background job whose start time is later than now as clock skew in `llmenv doctor`, and name a recall ring and a pending transcript link stamped in the future the same way, instead of an age of zero. [fix:cli] [#4043]
- Give one notice for the background jobs that could not be resumed, one for the jobs that were removed because they can never run again, and one for the destinations that the inherit pass skipped because they are symlinks, each with the count and the first cause, instead of one notice for each job or file. The log keeps the detail of each. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#background-work-that-did-not-finish). [fix:hook] [#4197]
- **BREAKING:** Carry `handler.timeout` (seconds) from a bundle hook to the generated hook entry of Claude Code, opencode, and Crush, and refuse a hook or handler key that llmenv does not know, and a `timeout` outside 1 to 86400 seconds, so a dropped key is an error and not a silent loss. A config with an unknown key on a hook or handler no longer loads, and the error names the key. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration). [fix:adapter] [#3931]
- Let the cleanup judge a folder by its other files when one file has a modification time more than 30 days ahead of the clock, as a pytest artifact from the year 2096 did, instead of keeping the whole tree for ever. A time less than 30 days ahead is still kept after a clock step back. See [the clean command](https://phaedrus1992.github.io/llmenv/docs/commands#clean). [fix:cache] [#4132]
- Set a cache or `state/tmp` folder that no process can read to `0700` during the cleanup sweep, so one such folder no longer keeps the whole tree. The sweep logs the path, never changes a link, and reports a folder that another user owns once. See [the clean command](https://phaedrus1992.github.io/llmenv/docs/commands#clean). [fix:cache] [#4200]
- Replace an llmenv hook entry whose shape changed, such as the `/tmp` guard that gained `onFailure`, instead of leaving both entries in `settings.json` so the guard runs twice. The match is on the event, the matcher, and the command, so it needs no sidecar. [fix:adapter] [#4210]
- Pass `-n -P` to `lsof` in the state/tmp sweep, so a slow reverse DNS lookup no longer stops the sweep on every SessionStart. [fix:doctor] [#4208]
- Share a five-second budget across the recall calls of a session start. A call past the budget is cut, and the agent is told. The `config-context` cost is tracked in #4018. [fix:hook] [#3899]
- Share a three-second budget across the recall calls of a prompt and of a subagent start, so a slow memory server cannot hold either longer, and let the recall breaker count a call that a budget cuts off after it started, so a server that is always too slow opens the breaker. A cut call is not a failed recall in the other counts. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp). [fix:hook] [#4023] [#4022]
- Treat a timestamp in the future as expired in the read-once cache, the pending subagent queue, the job checkpoint start, and the shared MCP session id, so a clock that stepped back cannot keep an entry alive. A cache staging folder with a time in the future is still kept, and the clock skew is now reported with its path. [fix:hook] [#3907]
- Print a line and tell the agent when a credential cache or a dead-folder marker is ignored, with the file path and the fix, so the person learns why the account was replaced. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#the-agent-sees-an-llmenv-notice). [fix:auth] [#3904]
- Show a memory recall ring with no call in the last day as info in `llmenv doctor` when it failed often, as for a stuck ring, so old failures no longer read as current. [fix:doctor] [#3912]
- Shorten the notices of a hook output to whole notices when they pass the point where Claude Code cuts a hook output, so a flood of notices on `PreCompact` no longer makes compaction fail. [fix:hook] [#3357]
- Stop a second code index job of one project while the first runs. Each job holds a lock file beside its checkpoint. [fix:hook] [#3914]
- Match an opencode `Notification` hook's `matcher` against the `permission_prompt` type. A `matcher` on an event that passes no tool name is rejected when the opencode config is generated. [fix:opencode] [#3003]
- Show the statusline usage delta only against a sample from the same usage window. A sample from an earlier window, or one dated after now, gives no delta. [fix:statusline] [#3911]
- Check only the skill folders that a render wrote, and remove a leftover `skills/<name>` folder that no active bundle owns, so a removed plugin no longer leaves every adapter stale with a "missing SKILL.md" warning. [fix:adapter] [#4184]
- Run the recall of the detached consolidation job under the recall breaker, so a dead server costs three failed calls, not one 30-second wait for each rule. [fix:consolidation] [#4041]
- Print one notice for all background jobs that gave up, with the count and the checkpoint folder, instead of one line for each job. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#background-work-that-did-not-finish). [fix:hook] [#4182]
- Name the file that was read, its top-level keys, and the `claude auth status` result when `llmenv login` finds no account, so the cause of the failure shows in the error. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#llmenv-login-says-no-oauthaccount-was-found-changed-in-v3150). [fix:cli] [#3997]

## [3.14.1] - 2026-11-20

3.14.1 is a packaging fix for 3.14.0.
The `llmenv` crate of 3.14.0 never reached crates.io, because `cargo publish` rejected a dev-dependency of the crate on itself (#3936).
3.14.1 holds the same changes as 3.14.0, and it publishes all five crates.

**Release.**
Install 3.14.1, not 3.14.0, from crates.io or Homebrew, because 3.14.0 has no `llmenv` crate on crates.io (#3936).

### Fixed

- Publish the `llmenv` crate. The crate named itself as a dev-dependency with a version, so `cargo publish` looked for the crate that it was publishing and stopped. The dev-dependency has no version now, and `cargo publish` drops it. [fix:release] [#3936]

## [3.14.0] - 2026-11-20

3.14.0 adds opencode 2.x and Crush adapter features, trace telemetry for timing, and `llmenv prefill`.
It also stops one conversation from changing the tasks of another, and it replaces many silent failures with notices that name the cause and the fix.

**Breaking changes.**
`llmenv clean --older-than` refuses months and years, which have no fixed length, so use weeks or days (#3790).
`llmenv memory prune` and post-session consolidation read the ICM recall as JSON, so they need icm 0.11.5 or later (#3368, #3371).
The status data field `prunable_partial` is now `unreadable` (#3110).
`llmenv export` and `llmenv regenerate` fail when the llmenv binary path is not UTF-8 or is unknown (#3060).
A failed opencode tool call goes to `PostToolUseFailure`, so a bundle hook on `PostToolUse` no longer sees it.
`llmenv task session start --replace` refuses to abandon a session that another conversation started, unless `--other-session` names it (#3487, #3480).
A TaskUpdate that changes a task of another conversation's session is refused (#3478).
A statusline widget shows `?` where it showed a text label such as `pr: gh failed` (#3745).

**Adapters.**
opencode 2.x runs six more Claude Code hook events, and it gets MCP tool tiers as permission rules and the effort level as a model variant (#2848, #2977, #2847).
Crush gets `CRUSH.md`, `disabled_tools`, the `agent` and `question` tool names, bundle env vars, and the llmenv PreToolUse guards (#2872, #2873, #2874, #2875, #2876).
`on_failure: block` makes a guard hook that cannot run block the action in Claude Code 2.1.295 or later (#3101).

**Diagnostics.**
`LLMENV_TRACE_TIMING` adds lines for child processes, recall ledger locks, file counts, widgets, and session-start phases, and `LLMENV_TRACE_FILE` writes them as JSON Lines (#3009, #3010, #3011, #3012, #3013, #3014, #3015, #3016, #3017, #3018, #3019, #3020, #3025, #3027).
`llmenv prefill` shows the size of the prompt prefill and the changes that miss the cache (#3102).
`llmenv doctor` warns about hook commands that name a temporary binary or the bare `llmenv` name (#3119, #3049, #3392).

**Task tracker.**
Task commands, the TaskUpdate tool, and the id-less session pick refuse another conversation's session unless `--other-session` names its owner (#3478, #3480, #3487).
A session that your engine process started still counts as yours after `/clear` (#3905).
A task with a bad timestamp or an unreadable file is named in an error or a notice, not skipped without a word (#3882, #3883, #3859).
A chain of 100000 tasks no longer overflows the stack (#3757, #3767).
Task commands, hooks, and the status line read the task store once, not many times (#3466, #3468, #3474, #3477, #3479, #3743).

**Hooks and notices.**
Fail-open hook paths now tell the agent the cause and the fix (#3320, #3457, #3462).
Hook commands name the running llmenv binary, so a project folder on `PATH` cannot put its own `llmenv` into an engine config (#3081).
Each memory is sent once by its ICM record id, and `llmenv memory prune` reads up to 200 records (#3369, #3419).
A `PreToolUse` hook runs about 5 ms faster, and `TurnStart` with memory off runs about 25 ms faster (#3127).

**Statusline.**
The `pr` widget refreshes in a detached process and shows the last PR in grey, so a slow `gh` does not show `#?` (#3889).
`usage_5h` and `usage_7d` can show the reset time as a clock time (#3022).
A widget with unreadable data keeps its format and shows `?` (#3745, #3110, #3071, #3054).

**Cleanup and state.**
`llmenv clean` and the cache sweeps keep a file restored with an old mtime, because they judge age by the later of mtime and change time (#3195, #3275, #3292, #3314, #3321).
They name the cause of each failed removal, and a partial delete no longer leaves old builds in `state/tmp` (#3077, #3184).
`llmenv doctor` and `llmenv clean` skip the `lsof` call when no entry is old enough to remove (#3039).

**Security and auth.**
A session log path that is a symbolic link is refused (#3117).
An unreadable keychain credential is an error, not a fall back to the file credential (#3067).
A login token is judged with a 5-second clock-skew tolerance, so a fast clock does not discard a live login (#3098).
An unreadable auth cache entry is counted and named, and inheritance fails with the file and the fix when none is readable (#3813, #3842, #3857).
`rustls-webpki` and `webpki-root-certs` are updated for RUSTSEC-2026-0382 and RUSTSEC-2026-0383.

### Added

- Warn in `llmenv doctor` when hook commands name a binary in a cargo `target` folder or a temp folder, or a binary that was removed after it started. [feat:doctor] [#3119]
- Show the reset time of the `usage_5h` and `usage_7d` widgets as a local clock time, with `display: clock_24h` or `display: clock_12h`. A 7-day window also shows the weekday. The default is still the countdown. [feat:statusline] [#3022]
- Warn in `llmenv doctor` when hook commands use the bare `llmenv` name, and name the fix. [feat:doctor] [#3049]
- Run six more Claude Code hook events on opencode 2.x: `SubagentStart`, `SubagentStop` (foreground subagents only), `Notification`, `PreCompact`, `PostModelSwitch`, and `PostToolBatch`. The events and their opencode sources are in [Hook events on opencode](https://phaedrus1992.github.io/llmenv/docs/engines#hook-events-on-opencode). [feat:opencode] [#2848] [#2977]
- Write the merged agent instructions to `CRUSH.md` in the Crush config dir, so Crush loads them as global context. [feat:crush] [#2872]
- Render opencode MCP tool tiers as permission rules. Read-only and mutation tools allow, and destructive tools ask. [feat:opencode] [#2847]
- Send the effort level to the opencode large model as a variant, `provider/model#<effort>`. [feat:opencode] [#2847]
- Render an unscoped Crush `deny` rule to `options.disabled_tools`, which removes the tool from the agent. A rule scoped to a pattern or path is still not rendered, and it is logged. [feat:crush] [#2873]
- Map `Task` to Crush's `agent` tool, and add `AskUserQuestion` as a neutral tool that maps to Crush's `question` tool (Crush v0.85.0 or later). [feat:crush] [#2874]
- Render bundle env vars (`capabilities.env`) to the top-level `env` key in `crush.json`. [feat:crush] [#2875]
- Extend `LLMENV_TRACE_TIMING` with `[LLMENV_SPAWN]` lines for child processes, `[LLMENV_LEDGER]` lines for recall ledger locking, `[LLMENV_MATERIALIZE]` file counts per adapter, per-widget statusline timing, session-start sub-phases, and one `llmenv-trace` marker each for `export` and `regenerate`. Markers carry `"v": 1`. Set `LLMENV_TRACE_FILE` to append every trace line as JSON Lines. See [Trace telemetry](https://phaedrus1992.github.io/llmenv/docs/trace). [#3009, #3010, #3011, #3012, #3013, #3015, #3016, #3017, #3018, #3019, #3020, #3025, #3027]
- Emit a `[LLMENV_DETACHED]` trace line when each detached job (consolidation, ICM store, session-log record, CBM index) exits. The line carries job kind, wall time, CPU time (macOS), MCP call count, and exit status. See [Trace telemetry](https://phaedrus1992.github.io/llmenv/docs/trace#llmenvdetached). [#3014]
- Add `on_failure: block` to a bundle hook handler, so a guard hook that cannot run blocks the action in Claude Code 2.1.295 or later. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration). [feat:adapter] [#3101]
- Add `llmenv prefill`, which reads a Claude Code transcript and shows the prompt prefill size, the largest tool schemas, the shape changes that miss the cache, and the cache breakpoints. See [`prefill`](https://phaedrus1992.github.io/llmenv/docs/commands#prefill). [feat:cli] [#3102]

### Changed

- Keep a marketplace plugin whose source kind is `command`, such as `xcode`, instead of skipping it with a warning. Claude Code runs the command, and llmenv runs nothing. See [the plugin docs](https://phaedrus1992.github.io/llmenv/docs/plugins). [fix:plugins] [#3584]
- Replace the unmaintained `humantime` crate with `jiff`. `llmenv clean --older-than` now refuses months and years, which have no fixed length, and says to use weeks or days. A session age reads `1d 2h` where it read `1day 2h`. See [the clean command](https://phaedrus1992.github.io/llmenv/docs/commands). [refactor:deps] [#3790]
- Name the content scopes whose state is unknown in a warning, when part of the working directory cannot be read. Such a scope stays inactive, as before, and a scope that matched stays active. See [the scope docs](https://phaedrus1992.github.io/llmenv/docs/configuration). [feat:scope] [#3330] [#3083]
- Refuse `llmenv task session start --replace` when it would abandon a session that another conversation started, unless `--other-session <id>` names that session. `--resume` is unchanged. See [the task commands](https://phaedrus1992.github.io/llmenv/docs/commands). [fix:task] [#3487] [#3480]
- Statusline `tasks`, `branch`, `pr`, `icm`, `throttle`, and usage-delta widgets keep their format and show `?` when their data cannot be read, as the zone widgets do. They no longer swap in a text label such as `pr: gh failed`; the cause goes to the log. See [the statusline docs](https://phaedrus1992.github.io/llmenv/docs/configuration). [feat:statusline] [#3745]
- Read tool versions with the `semver` crate. A version with a leading zero, such as `2.01.0`, or an empty pre-release is no longer a version. [refactor:util] [#3510]
- Give a session pick that cannot name its cause a message for every case. [refactor:task] [#3602] [#3603]
- Read the task store once in `llmenv task clear --session`, and the session store once in `llmenv task session show`, `summary`, `edit`, `note`, and `finish` with no id. `clear --session` takes the deleted tasks from the delete itself, so a failed delete no longer reads the store again. [perf:task] [#3743]
- Show how many entries a partial cache size left out. The `cache` widget reads `at least 1.2 GiB (3 unreadable)`, the status data holds the count in `unreadable` (it replaces `prunable_partial`), and the first cause of a run is logged at `info`. [feat:statusline] [#3110]
- Make the `peak` widget and the `{reset}` clock of `usage_5h` and `usage_7d` keep the configured format when the time zone cannot be read. Each shows `?` where the value goes, and logs a warning. The peak widget showed `unknown` and the usage widget showed the countdown. [feat:statusline] [#3071]
- Refuse a session log path that is a symbolic link when the file sink starts, with a notice that names the path. Rotation measured the link target but renamed the link. [fix:session-log] [#3117]
- Save the repeat-detect counter and the recall health ring without a disk flush. The flush (`fsync`) costs about 5 ms per write on macOS, so a `PreToolUse` hook runs about 5 ms faster. A power loss can leave one of these two files empty, and the next hook replaces it with a fresh one. Other state files keep the flush. [perf:hook-run] [#3127]
- Scan the repeat-detect state directory for stale files once per session, on the first save, and not on every tool call. [perf:hook-run] [#3127]
- Skip the project lookup (a git subprocess) at `SessionStart` and `TurnStart` when no memory backend resolved, so `TurnStart` with memory off runs about 25 ms faster. A run with no memory backend no longer shows the notice that memory was skipped because git could not run. [perf:hook-run] [#3127]
- Show `?` for the prunable cache size in the statusline when the size cannot be read. The field no longer disappears. [feat:statusline] [#3054]
- Skip a write when an owner-only file already holds the same bytes at the same mode, so a repeat `llmenv regenerate` leaves current files untouched. An existing file with a looser mode, such as 0644, is now tightened to 0600 on its next write. [#3020, #3024]
- Run llmenv's PreToolUse guards on every Crush tool call, including the commit gate, cd guard, read-once, repeat detection, and slippage. Crush tool names map to Claude Code's names first, so these guards now apply to Crush sessions. [feat:crush] [#2876]
- Stop writing the model `reasoning` flag to the opencode config, because opencode 2.x drops it. [feat:opencode]
- Send a failed opencode tool call to `PostToolUseFailure`, not `PostToolUse`, as Claude Code does. Bundle hooks on `PostToolUse` no longer see failed calls. [fix:opencode]
- Skip the `lsof` call in `llmenv doctor` and `llmenv clean` when no entry under `state/tmp` or `state/codebase-memory` is old enough to remove. `lsof` can take up to a minute on a hung mount. [perf:doctor] [#3039]
- Show warnings on stderr by default. `RUST_LOG` still overrides the level. [fix:cli] [#3061]
- Name the running llmenv binary in hook commands, not the first `llmenv` on `PATH`. A project folder on `PATH` can no longer put its own `llmenv` into an engine config. [fix:hook] [#3081]
- Log a warning on a hook or statusline path only for a degraded result. A stale MCP session, a read-once path that does not exist yet, and a pipeline failure that is already shown on stderr now log at debug level. [#3082]
- Warn in `llmenv doctor` below icm 0.11.5, and name the fix `Fix: upgrade icm to 0.11.5 or later`. A memory host with no `icm` on `PATH` gets the install fix too. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#memory-backend-issues). [feat:doctor] [#3371]
- Read the ICM recall as JSON in `llmenv memory prune` and post-session consolidation, so they need icm 0.11.5 or later. A reply that is not a JSON list of records fails with a named error and the fix, and prune forgets nothing. The prune summary no longer has the `unread` line. See [`memory prune`](https://phaedrus1992.github.io/llmenv/docs/commands#memory). [feat:mcp] [#3368]
- Send each memory once by its ICM record id, so two memories with the same text are both sent. A session state from an older llmenv still skips the memories it sent. See [Adaptive recall](https://phaedrus1992.github.io/llmenv/docs/mcp#adaptive-recall-added-in-v3120). [feat:hook] [#3369]
- Fail `llmenv export` and `llmenv regenerate` with the path and the fix when the llmenv binary path is not UTF-8 or unknown, in place of writing hook commands with a bare `llmenv` that a `PATH` entry could shadow. `llmenv doctor` uses the same lookup. [feat:adapter] [#3060]
- Check the llmenv binary that the rendered hook commands name in `llmenv doctor`, not only the binary that runs doctor, so an old render that names a cargo `target` or temp binary, or a bare `llmenv`, is reported. [feat:adapter] [#3392]
- Skip the resume cost notice on subscription auth with Claude Code 2.1.304 or later, which warns about an expensive resume itself. API key, gateway, and cloud provider sessions keep it. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration). [feat:hook] [#3103]
- Name the task of a session with no owner once per conversation in the question reminder, instead of at each question. [feat:hook] [#3187]
- Print the OAuth credential drop lines of `llmenv clean` with the same words as `llmenv doctor --gc`. [refactor:cli] [#3087]
- Read each marketplace manifest once per `llmenv export` and `llmenv plugin-sync`, not once for each selected plugin of that marketplace. The notice for a plugin that an unreadable manifest drops now names the cause. [perf:cli] [#3447]
- Read each parent task once when `llmenv task reopen` checks several sub-tasks of one parent. An unreadable parent task file is named in the error, and no task changes. [perf:task] [#3463]
- Read the task store once per Stop and SessionStart hook run and once per status line render, not once for each reminder and each session. [perf:task] [#3466]
- Read the session files once per Stop and SessionStart hook run, not once for each reminder. [perf:task] [#3468]
- Share that read with the task tracking check of the Stop hook, which read both stores again. [perf:hook] [#3472]
- Read each store once in the TaskCreate redirect. `llmenv task start`, `llmenv task done`, and the TaskUpdate redirect read the task store once, and `task done` reads the session counts for its hint from the same read (#3485, #3482). A failed TaskUpdate now says `couldn't update task '<id>'` with the full cause, for a bad id and a refused change alike, and says which task got its note. [perf:task] [#3474]
- Read the task store once in `llmenv task note`, `wait`, `clear`, `add`, `ls`, `start`, `block`, `edit`, and `reopen`. `start --reopen` reads it a second time after the reopen writes. `clear` reads the caller once (#3485). The ownership check now hands its resolved task to the command, so the check and the change always act on the same task. [perf:task] [#3477]
- Read the task store once in `llmenv task session start --replace` and `llmenv task session finish`, and the session files once in `llmenv task ls --current-project`. Before, `--replace` read the whole store once for each session that it abandoned. [perf:task] [#3479]
- Resolve a bare task slug to an exact match in any session first. A finished session's task is reachable by its exact slug, where an open session's prefix match used to win. See [the task commands](https://phaedrus1992.github.io/llmenv/docs/commands). [fix:task] [#3832]

### Fixed

- Say that a duration is not in the required range when `--older-than` or another age value is too large for its unit, such as `999999999999999d`. Before, llmenv called every such value a calendar unit and told you to use weeks or days. [fix:util] [#3860]
- Stop the `pr` widget from showing `#?` for a branch that has a PR when `gh` is slow. A cache entry that is not fresh starts a refresh in a detached process with an 8-second limit, and the render does not wait. A failed or due lookup keeps showing the last PR for up to a day, in grey. A failure is cached for 10 seconds, not 60, and a failure with no kept PR shows its cause, such as `#? timeout`. See [the statusline widgets](https://phaedrus1992.github.io/llmenv/docs/configuration#statusline). [fix:statusline] [#3889]
- Fail a task read when a task `updated_at` is not RFC 3339, and fail a session read when a session `started_at` is not. The error names the file and the fix. A lenient task listing skips the task with a notice. See [the task commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#3882]
- Print the count and the first cause of the task files that `llmenv task ls` skips on stderr, so a shorter list has a stated reason. See [the task commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#3883]
- Show the `--other-session` flags in the `--replace` text of the `llmenv task session start` checkpoint, so the text names what the refusal needs. See [the task commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#3895]
- Tell a failed `ps` check from a session that is not yours. `llmenv task session start` marks a session tied to your process as "may be yours", and the `--replace` refusal says llmenv cannot tell. See [the task commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#3858]
- Tell a process of another user from a process of yours when a signal is refused. `llmenv doctor --restart-memory-proxy` reports a pid of another user as its own outcome, and fails with the cause when a sandbox blocks the signal to your own proxy. See [the memory proxy](https://phaedrus1992.github.io/llmenv/docs/mcp). [fix:mcp] [#3835]
- Reclaim a proxy spawn lock when its pid now names a newer process of yours, such as after a reboot. The lock records the start time of its holder. See [the memory proxy](https://phaedrus1992.github.io/llmenv/docs/mcp). [fix:mcp] [#3795]
- Refuse to change a task whose `created_at` or `updated_at` is not RFC 3339, as the listing already skips it, and name the file and the fix. See [the task commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#3882]
- Treat a session `last_activity` in the future as "cannot tell" when `llmenv task session start` checks who owns a session, so a wrong clock cannot make another engine's session look like yours. [fix:task] [#3858]
- Rewrite a status line usage sample that is stamped in the future, so the pace delta does not keep an old reading after a clock step. [fix:statusline]
- Log each bad-timestamp warning once per record and value, not twice. The dedupe sets for these warnings are now bounded. [fix:util] [#3863]
- Fail a task read when a task `created_at` is not RFC 3339, and name the file and the fix. A lenient listing skips that task with a notice, so the task no longer sorts to the head of the queue without a notice. [fix:task] [#3856]
- Give the real refusal reason for a session read, such as `llmenv task session show`. An unidentified caller gets its own reason, not a claim that another conversation owns the session. [fix:cli] [#3861]
- Skip an auth cache entry whose `last_seen` is not RFC 3339, and count it as skipped. When no entry has a readable `last_seen`, inheritance fails with the file and the fix, instead of picking an arbitrary account. [fix:auth] [#3857]
- Record a notice for an unreadable or future `last_activity` in `llmenv task session ls` and at the session checkpoint, instead of showing `unknown` with no reason. [fix:session] [#3859]
- Name the record in the bad-timestamp warning, so each record with an unreadable timestamp is named once. A warning for the winner of a `max` now says the pick may be a tie. [#3851]
- List open sessions with an unreadable start time in a stable order with `llmenv task session ls`. [#3855]
- Report a task that `llmenv task show --next` skips because of a missing parent, a parent loop, or a parent of another session, on stderr with its fix. [fix:task] [#3777]
- Keep the `--other-session` audit note when a command crashes after its change: the note is journaled first, and the next `llmenv task` command writes it. A note that a crashed command had claimed is written too, because the journal is locked and no longer guarded by a process id check. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#3762] [#3783]
- Do not follow a link at the project `.claude` folder or at its settings files in the subscription-auth check, and do not follow a linked session log in the record count. A linked settings file now keeps the llmenv resume notice. See [configuration](https://phaedrus1992.github.io/llmenv/docs/configuration). [fix:hook] [#3785]
- Exit with status 3 when a task command saved its change but could not write the `--other-session` audit note. A failed change still exits with status 1. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#3765]
- Pass a re-read through when the file size changed, even when the modification time did not. Read-once compared only the modification time before. See [configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresread_once). [fix:hook] [#3226]
- Show a dropped detached-trace line, a failed trace rotation, skipped stranded transcripts, a failed status-line plugin or session-log read, and a skipped inherit copy as agent notices with a fix, and log each notice once. [fix:notice] [#3226]
- Refuse a named pipe or a linked folder at a bundle cache target, and remove a partial `.llmenv-upgrade.bak` after a failed backup in `llmenv upgrade`. [fix:materialize] [#3226]
- Treat a live process of another user as alive when llmenv checks a process id, so the proxy lock, the cache sweep, and the pidfile check no longer treat it as gone. [fix:mcp] [#3782]
- Tell the agent to finish the open sub-tasks first when the next task is a sub-task of the task in progress, and not to close the parent. [fix:hook] [#3780]
- Make the Stop reminder with a task in progress, the commit gate, and the repeat reminder name a start only when it works, and give the reason when no queued task can start. [fix:hook] [#3776]
- Make `llmenv task show --next` offer only a task that `task start` accepts, and make the `task done` refusal for an open task name a start only when the start would work. Otherwise it names the refusal. [fix:task] [#3773]
- Make the Stop, idle-session, and stalled-parent reminders name only a task that `llmenv task start` accepts. They now check the blockers, the queue, and the ancestors, as the start does, and name the refusal when no task can start. [fix:task] [#3770]
- Report a hook payload with no event name for Crush too, as for the other engines. [fix:hook-run] [#3769]
- Add a notice when a hook payload parses but names no event, and name the fallback that is used. [fix:hook-run] [#3766]
- Show the reason when no task can start. The Stop reminder and the idle-session reminder name the first open task and its unmet or looping blocker, and no longer advise a start that fails. [fix:task] [#3763] [#3764]
- Render the task tree with an explicit stack, so a chain of 100000 sub-tasks cannot overflow the stack. [fix:task] [#3767]
- Add a notice when the throttle hook gets a payload with no `hook_event_name`, or an event that maps to no name. [fix:hook] [#3760]
- Name the sessions already abandoned, and the tasks already untagged, when `llmenv task session start --replace` fails part way. [fix:task] [#3759]
- Make the Stop reminder name only a next task that can start. A task with an unmet or looping blocker is skipped. The blocker walk no longer recurses, so a chain of 100000 done tasks cannot overflow the stack. [fix:task] [#3757]
- Report a failed `--other-session` note of a `TaskUpdate` redirect next to the saved change, and not as a failed update. [fix:hook] [#3755]
- Read the session id that `icm_transcript_start_session` returns when the reply has a hint line after the JSON object. The reply was rejected as a malformed id. [fix:session-log] [#3754]
- Fail `llmenv config-context` with an error that names the input when stdin is not JSON or has no `hook_event_name`. It used to print a made-up `SessionStart`. Empty stdin still means `SessionStart`. [fix:cli] [#3752]
- Name the tasks that `llmenv task session start --task` already added when a later add fails. [fix:task] [#3750]
- Record the `--other-session` audit note and touch the sessions of the tasks that changed when `session finish --abandon-open` or `task reopen` fails on a later save. [fix:task] [#3749]
- Count the entries that the size walk skipped inside a stale `state/tmp` folder in the "could not be read" count of the session notice. [fix:materialize] [#3746]
- Refuse `llmenv task start` for a sub-task whose open ancestor, at any level, belongs to another session, which links made before v3.14.0 allowed. The error names the parent and the fix, `llmenv task edit <task> --no-parent`. [fix:task] [#3619]
- Report a loop in the parent links on the next-task path. A task that waits on a blocker with a loop is not offered as the next step, and the idle-session reminder and `llmenv task show --next` name each such task, the loop, and the fix. A loop that passes through the waiting task is an error too, and `llmenv task start` reports it. [fix:task] [#3618]
- Refuse a session of another conversation in the task writer for every session choice, not only in the callers. A new caller of the writer can no longer add a task to a foreign session by naming it, and the writer saves the `--other-session` note in the same write as the task. `task add --session` reads the session store once, and the TaskCreate redirect reads one session file for its freshness check, not the whole store. [fix:task] [#3587] [#3617] [#3748]
- Make `llmenv upgrade --beta` offer a pre-release. A tag such as `v3.3.0-beta.1` did not parse, so the command compared it as equal to the installed version and said "Already at latest". A tag that is not a version is now an error that names the tag. [fix:upgrade] [#3510]
- Refuse a task blocker that would close a loop, from `task block` and `task edit --block-on`. [fix:task] [#3505]
- Check the session of `task add` under the task store lock, wait at most ten seconds for that lock, and name every promoted ancestor when a `task start` save fails. [fix:task] [#3505]
- Say that the task store cannot be read when a TaskUpdate fails on it, not that the id is wrong. [fix:hook] [#3505]
- Keep the notice of a failed detached job to a fixed text, with the cause in the log, so one project's text does not reach another project's agent through the notice spool. A folder of broken spool entries no longer starves the notices after it. [fix:hook] [#3507]
- Tell the agent about failures that hooks only logged: a dropped `on_failure: block`, a transcript line longer than the tail window, a failed spawn of a store or consolidation job, a failed consolidation store, and a refused session id. [fix:hook] [#3506] [#3507]
- Refuse a state file that ends inside a character, with its path in the error, instead of reading a shorter text. Name a codebase-memory result that is over its size cap. [fix:cli] [#3508]
- Keep the `llmenv memory diff` baseline when the recall reaches its record limit, and say when `llmenv memory prune` read that limit. A recall reply that is not a list no longer echoes its text into the error. [fix:cli] [#3508]
- Keep a `.tmp` staging folder in the cache gc while its writer is alive. Count a removal only when the path is gone, keep every failure cause, and keep a copy whose age cannot be read. [fix:materialize] [#3509]
- Report a malformed `hooks` or `statusLine` value in `llmenv doctor` as unreadable, and read the llmenv program past an `env NAME=value` prefix. [fix:cli] [#3509]
- Count and name only this conversation's task sessions in the status line `tasks` widget, plus sessions with no owner. Two conversations in one project no longer see each other's work. [fix:statusline] [#3196]
- Tell the agent once per session when a bundle fires with no content folder, so a memory backend that it may declare is not silently missing. [fix:hook] [#3218]
- Tell the agent when session-log retention is skipped, when the reaper cannot remove or read its folder, or when a session log has a future modified time. These failures were logged only at a level the hook hides. [fix:hook] [#3379]
- Tell the agent when the session-log path cannot be resolved, so the file log is off for that event. [fix:hook] [#3379]
- Log a corrupt slippage stats log's move-aside error once per Bash call, not twice. [fix:hook] [#3373]
- Prune corrupt slippage stats-log copies (`*.json.corrupt` and `*.json.corrupt.N`) after 7 days, as the stats log they came from. They were kept on disk forever before. [fix:hook] [#3372]
- Log the unknown-bundles-folder message at warning level only when a codebase-memory `index_path` is set. Otherwise it stays at debug level. [fix:cli] [#3278]
- Skip a `state/tmp` entry that another process removes during `llmenv clean`, instead of reporting it as unreadable. [fix:materialize] [#3276]
- Keep state files, locks, and codebase-memory index units that are restored with old mtimes. The state prune and the cbm sweep now judge age by the later of mtime and change time, as `state/tmp` does. [fix:hook] [#3275]
- Keep a tree unpacked with old file mtimes (`tar -x`, `cp -p`) in `llmenv clean`. The cache and `state/tmp` sweeps now judge a file by the later of its mtime and its change time, so an unpack reads as new. [fix:materialize] [#3195]
- Report an unreadable codebase-memory bundle config in `llmenv clean` when no `state/tmp` entry is old. It used to exit 0 with no message. [fix:materialize] [#3195]
- Export validates every variable before it prints, so one bad value prints no `export` line, and `eval` never sources part of the environment. [fix:cli] [#3268]
- A failed throttled config pull is a notice for the agent, and export still runs on the config it has. [fix:cli] [#3268]
- `llmenv sync --dry-run` refuses a file name that is not UTF-8, instead of printing a replaced name. [fix:cli] [#3268]
- `llmenv init --path` leaves the mode of an existing folder unchanged, and the starter files are owner-only. [fix:cli] [#3268]
- Tell the agent when scope matching is off because the hostname, `$USER`, or the working directory cannot be read. The failure reached only the error log before, so the agent ran with a different scope and no reason. [fix:scope] [#3224]
- Refuse an unreadable log folder that you chose, instead of changing its mode. Cache cleanup again restores write access to an unreadable llmenv cache folder, so GC can remove it. A link in place of either folder is never changed. [fix:paths] [#3223]
- Reject symlink, FIFO, and device session-log paths before rotation or append. The fix hint names `session_log.file.path`; Unix opens also reject link and FIFO substitutions. [fix:session-log] [#3117]
- Judge a symlink in state-file pruning by the link's own age, and remove the link itself. A fresh link to an old file is no longer pruned, and an old link is pruned without touching its target. [fix:hook] [#3094, #3108]
- Stop a corrupt session map from replacing the first aside copy when the aside name cannot be checked. The map stays in place and the error names it. [fix:hook] [#3108]
- Refuse a `known_files` key that contains `..` in every build. A release build no longer joins it into the cache path. [fix:adapter] [#3107]
- Stop showing `pr: gh failed` on a branch with no open PR. Real `gh` prints "No pull requests found" with a capital N, and that now counts as no PR. [fix:statusline] [#2975]
- Print a hint to add the next step when `llmenv task done` closes the last open task in a session. The all-done stop reminder now says that a question blocks only its own step, and that a running CI job is not a stop point. `task session start` without tasks suggests adding the known steps. [fix:task] [#2987]
- Stop reading the keychain on every shell prompt when the credential is expired. A dead read is held back for five minutes, and a dead folder credential is no longer written over the cache. [fix:auth] [#3008]
- Run `lsof` in the once-a-day stale `state/tmp` check only when an entry is a candidate. When no entry is stale, the SessionStart hook no longer waits 0.4 to 2.7 s. [fix:materialize] [#3031]
- Block an opencode `failClosed` hook that exits with any code other than 0 or 2, or dies on a signal. Such a hook used to let the call through. A block from a SessionStart or PostToolUse hook now reaches the agent, hook errors print where they occur, and a malformed hook table is named on every request. [fix:opencode] [#2979]
- Write hook commands with llmenv's absolute PATH location, so a repository that holds its own `llmenv` file cannot run in its place. A bare `llmenv` is used only when no absolute PATH folder holds it. [fix:hook] [#2956] See [the troubleshooting page](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#a-program-is-reported-as-not-found).
- Panic instead of writing a stdio server as a remote `http` server, if a stdio value ever reaches the remote renderer. A wrong `type` no longer reaches a config. [fix:adapter] [#2992]
- Fail the cache size estimate when a path cannot be stat-ed or a directory cannot be listed, instead of reporting zero bytes. [fix:materialize] [#3038]
- Match git's "not a git repository" message without case in the task tracker, the memory project check, and the CLI git-repo check. [fix:task] [#3040]
- Stop `llmenv clean` from logging clock skew for a cache entry written during the GC run. The skew log now names the entry path. [fix:materialize] [#2954]
- Compute the peak widget window from the zone database, so a countdown across a DST change counts the real hours. The old rule was one hour off on that day. A zone that cannot be read shows `unknown` and logs an error. [refactor:statusline] [#3063]
- Stop `llmenv doctor` from reporting a failed codebase-memory GC when SQLite removes a `-wal` or `-shm` file during the scan. The false failure also forced an `lsof` run. [fix:cache-gc] [#3078]
- Report an index database whose age cannot be read, even when a server has it in use. Before, that failure was dropped silently. [fix:cache-gc] [#3078]
- Return an error for an unreadable keychain credential instead of falling back to the file credential, and name the fix. [fix:keychain] [#3067]
- Report a failed keychain delete as an error, not as "not found". [fix:keychain] [#3068]
- Show a partial prunable cache size as "at least N" in the status line and the stale-tmp hint. [fix:materialize] [#3058] [#3069]
- Log a failed ICM or session-log stat at warn, with the fix, instead of at debug. [fix:status] [#3062]
- Report failed credential drops in the `clean` and `doctor` GC summaries. [fix:gc] [#3073]
- Skip the codebase-memory folder that `features.codebase_memory` uses in the state GC. [fix:gc] [#3075]
- Judge a symlink by its own age in the cache GC and the session-log reaper. [fix:gc] [#3076]
- Name the cause of each failed cache removal, and log a clock-skew entry once per run. [fix:gc] [#3077]
- Log an unreadable working directory as an error, with the fix. Matching scopes still read as unmatched. [fix:scope] [#3070]
- Reject a widget `display` value that the widget does not accept, and name the allowed values. [fix:config] [#3059]
- Treat only an absent `git config` key as "not found", and scrub credentials from git errors. [fix:git] [#3053]
- Migrate the bare `llmenv statusline` command in existing statusLine settings, and keep other values. [fix:adapter] [#3051]
- Log the context and errors of the OpenCode SessionEnd hook. [fix:opencode] [#3037]
- Log the first failed `gh pr view` attempt, and name the fix when the lookup fails or times out. [fix:statusline] [#3036]
- Keep the template comments in `config.yaml` when `llmenv init` seeds settings. [fix:init] [#2964]
- Refuse a plugin whose marketplace name differs from the name in its manifest, and name the fix. [fix:plugins] [#3048]
- Warn when the session-log file sink cannot resolve a path, and name the fix. Before, it dropped events with only a debug line. [fix:session-log] [#3095]
- Judge a `state/tmp` entry with a future mtime by the clock-skew check, so its skew is logged. [fix:tmp-sweep] [#3096]
- Warn in `llmenv doctor` when a marketplace manifest declares another name, and name the fix. The cache GC removes a marketplace clone that no config entry names. [fix:doctor] [#3084]
- Show an unknown concept count, not zero, in the `icm` statusline widget when the ICM stats have no Topics line. [fix:status] [#3088]
- Log a missing cache directory and an unreadable size entry at debug, instead of at error on every status render. [fix:materialize] [#3088]
- Log the bundles folder error when no bundle needs it. [fix:doctor] [#3088]
- Show the reason from `security` when a keychain credential delete fails. [fix:auth] [#3088]
- Name the file when `settings.json` cannot be parsed for the statusLine or installMethod seed, instead of skipping it. A null `statusLine` is kept, and the log says so. [fix:seed] [#3088]
- Log a non-UTF-8 environment variable read error with its fix. Show the OpenCode plugin's kill and stdin errors in the hook result. [fix:hardening] [#3088]
- Refuse a symlinked cache directory in `llmenv clean`, and name the real folder. [fix:statusline] [#3089]
- Show an error for an unreadable `.git` in the statusline, instead of the branch of an enclosing repository. [fix:statusline] [#3089]
- Scrub credentials and control bytes from `gh` errors in the statusline log. [fix:statusline] [#3089]
- Stop a session-log file that cannot be written (a symlink, no permission, a full disk) from crashing llmenv with a stack overflow. The first failure for the path is logged as an error, and later ones at debug level. [fix:session-log] [#3136]
- Check `session_log.file.path` in `llmenv doctor`: a symlink, FIFO, socket, device, or folder there is named with the fix. `llmenv clean` now also removes old rotations of a configured path. The `session_log` status-line widget now counts the configured file. Hooks now expand a leading `~` in the path, so hook events no longer go to a `~` folder in the working directory. A relative path turns the file log off with an error, because it resolves against the repository in a hook. See [`session_log:`](https://phaedrus1992.github.io/llmenv/docs/configuration#session_log). [fix:doctor] [#3138]
- Stop the question reminder at the end of a turn from naming a task of a session that another conversation owns. The commit gate uses the same rule, so another conversation's task no longer counts as tracked work. [fix:task] [#3185]
- Remove old builds from `state/tmp` that a partial delete kept. An entry's age, in `state/tmp` and in the cache, now comes from its newest file, not from folder mtimes, and each build in `cargo-hawk-target` is judged alone. A removal that stops part-way names the path that another user owns. [fix:gc] [#3184]
- Refuse a link at a state or config folder that llmenv sets to owner-only, instead of changing the link's target. A folder left unreadable by an earlier bug is still repaired. [fix:paths] [#3137]
- Stop a corrupt session-map copy from being lost when two llmenv processes move a map aside at once. A failed cleanup of the empty reservation is now reported to the agent. [fix:session-log] [#3121]
- Refuse a trace field named `v` or `op` in release builds, not only debug builds. The trace line is dropped, and the error is logged. [fix:trace] [#3118]
- Report a memory backend with an invalid URL to the agent, not only on stderr. A bundle with missing content is still reported on stderr only, until a follow-up lands. [fix:hook] [#3129]
- Remove a dangling link at the read-once cache folder, and stop pruning a stale lock whose session file is a dangling link. Undo now removes a link to a folder and keeps the folder. [fix:state] [#3116]
- Make `llmenv doctor` refuse a link at the cache directory instead of writing its probe into the link's target. [fix:hook] [#3116]
- Show a configured memory backend that fails to load to the agent, with the cause and a fix. The failure used to reach only hook stderr, which the engine drops, so the agent saw no memory. [fix:hook] [#3129, #3202]
- Apply a 5-second clock-skew tolerance when checking whether a login token has expired. A clock that runs ahead no longer discards a live login. [fix:auth] [#3098]
- Show proxy lockfile, attribution, and probe cleanup failures to the agent, with the path or server name. These failures used to reach only stderr. [fix:mcp] [#3204]
- Show trace sink failures to the agent: a bad `LLMENV_TRACE_FILE` path, a failed stderr write, and a trace line dropped for a reserved field. [fix:trace] [#3205]

- Fail the hook when a bundle file key contains `..`, and name the bundle, the key, and a fix. The command used to fall back to a relative path that could run a different file. [fix:hook] [#3120]
- Log the cause at five error paths that used to fail silently, such as a bad `config.yaml` in `llmenv upgrade` and a plugin error on the status line. Read-once now passes a file through when its modification time is unknown, instead of treating the time as `0`. [fix:errors] [#3109]
- Stop cache cleanup and bundle file writes from following a link that appears during the write. An unreadable cache folder is now logged and is not repaired during cleanup. [fix:materialize] [#3203]
- Stop state file copies, state log rotation, and the recall ledger from following a link. A link no longer redirects a copy, a rotation, or a timestamp update to its target. [fix:materialize] [#3139]
- Show the agent a notice for MCP proxy pidfile and log failures, probe server errors, lock reclaims, dropped scope tags, and hook notices that lacked a fix. Each notice names the path or server and the fix. [fix:agent] [#3217]
- Fail the hook when a session lock's modified time cannot be refreshed, with the lock path and a fix line. The lock used to count as held, so a concurrent prune could remove a live lock. [fix:hook] [#3290]
- Tell the agent when a read-once or read-before-edit record cannot be removed on session reset. The failure used to reach only the log. [fix:hook] [#3291]
- Keep a session log that is restored with an old mtime. The reaper now judges age by the later of mtime and change time, as the state sweeps do. [fix:session-log] [#3292]
- Log the folder and the cause when a `state/tmp` entry cannot be read. The read error does not name the entry, so the log names the folder. [fix:tmp-sweep] [#3291]
- Remind the agent to finish or close a task after a `git push`, `gh pr create`, `gh pr ready`, or `gh pr merge` when the task stays in progress with tasks queued behind it. The end of a turn repeats the reminder every `stop_nudge_every` turns, default 5. [fix:task] [#3318]
- Name the cause in `llmenv doctor` when a `state/tmp` entry cannot be read. [fix:tmp-sweep] [#3313]
- Judge a throttle cache's age by the later of its mtime and change time, so a cache restored with an old mtime is kept. [fix:throttle] [#3314]
- Show the agent a notice that names the lock and the fix when a busy session lock makes a hook fall back. Before, only the log showed it. [fix:hook] [#3312]
- Tell the agent when a SessionStart field has the wrong type, and say that the resume cost notice is not shown this session. The notice used to be recorded too late to be sent. [fix:hook] [#3385]
- Key a missing read-once file by its folder, so two spellings of one path share one cache key. A dangling link is keyed by its raw path, and the agent is told. [fix:hook] [#3388]
- Tell the agent when a background hook child's log cannot open or its path cannot resolve, and when adaptive recall has no state folder. Each notice names the fix. [fix:hook] [#3387] [#3395]
- Log a failed save of the codebase-memory index result. The agent is not told yet, because the indexer runs in its own process. Partial fix: see #3398. [fix:hook] [#3386]
- Tell the agent when slippage stats or a background job checkpoint cannot be read or saved, or when hook output cannot take the resume cache notice. Each notice names the cause and the fix. [fix:hook] [#3320]
- Keep a rotated session log that was restored with an old mtime, for example by `tar -x` or `cp -p`. Rotation now ages a file by the later of its mtime and its change time, as the cache sweep already did. [fix:cache] [#3321]
- Fail a merge when two scopes at the same precedence set different values for one key or field, even when a higher-precedence scope also sets it. A config that merged before can now fail with a conflict error that names both scopes. [fix:merge]
- Show the session-log rotations that a `llmenv doctor` prune removed before it failed, so a partial prune no longer hides them. [fix:doctor] [#3334]
- Name the slippage stats log and its fix in the Write deny for an unreadable or corrupt log. The deny no longer tells the agent to read the file it tried to write. [fix:hook] [#3332]
- Run the cd guard, the task commit gate, the task reminders, and the slippage checks on a command that the Monitor tool starts. Claude Code 2.1.314 sends it under the tool name `Monitor`, and these guards matched only `Bash`, so they skipped it. [fix:hook] [#3354]
- Keep a corrupt slippage stats log as `<log>.corrupt` before a Read starts a new one, and name that copy in the notice. A second corruption takes the next numbered copy, and a log that cannot be read is left in place. See [the troubleshooting page](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#a-corrupt-file-appears-in-the-slippage-state-folder). [fix:hook] [#3349]
- Remove and report a session-log rotation whose name is not valid UTF-8. Such a rotation was never pruned and never named. [fix:prune] [#3351]
- Name the folder and the fix when the session-log rotation prune of `llmenv doctor --gc` or `llmenv clean` cannot read the log folder, and keep the operating system error, so a permission failure shows as one. [fix:session-log] [#3350]
- Judge every age check of the state cleanup in `llmenv doctor --gc` and `llmenv clean` by one clock, so the check that decides to run `lsof` and the sweeps that follow agree on which `state/tmp` entry or old codebase-memory index is old. [fix:doctor] [#3374]
- Stop the cache and `state/tmp` age checks from reading a file time whose nanosecond part is one second or more. Such a value could overflow the time and stop `llmenv clean`. [fix:materialize] [#3280]
- Skip a cache or `state/tmp` entry that another process removes during `llmenv clean` or `llmenv doctor --gc`, instead of counting it as a failure. The session log reaper no longer sends a notice for a log that another process removed first. [fix:materialize] [#3423]
- Read all the records that `llmenv memory prune` (up to 200) and post-session consolidation (up to 50) ask for. icm returned at most 20, because the request gave no token budget. [fix:mcp] [#3419]
- Name the cause when the `read_before_edit` guard denies a `Write` to a path it cannot resolve, and remove stray spaces from the deny text. [fix:hook] [#3389]
- Write a session log line that a reader can parse when an event cannot be serialized. The line used to hold only the timestamp. [fix:session-log] [#3390]
- Read `llmenv memory list` and `llmenv memory diff` from the JSON form of ICM recall. `list` shows up to 200 memories and their count, where it showed ICM's first 5, and strips control characters from each field. `diff` matches memories by id in its own snapshot, so an ICM upgrade no longer shows every line as changed and the session end dedup file is no longer overwritten. [fix:mcp] [#3421]
- Check the hooks of a bundle when llmenv loads it. A bundle hook with no command, no tool, or `on_failure` on an `mcp_tool` handler used to be accepted and rendered as a hook that runs nothing. [feat:adapter] [#3101]
- Report a failed branch lookup in the task tracker when git is killed by a signal or exits with an unexpected code, even when its stderr says "not a git repository". Only git's fatal exit 128 with that message is a folder outside git; the repository check and the project name lookup use the same rule, and a silent exit 1 is the only detached HEAD. [fix:task] [#3433]
- Count a file or a link inside a cache generation as kept in the `llmenv doctor --gc` and `llmenv clean` report, so the counts cover every entry. One stale `state/tmp` entry whose size cannot be read is counted as unreadable instead of failing the whole stale summary. [refactor:materialize] [#3277]
- Name the variable and the fix when `llmenv export` rejects an env var from an adapter. A NUL byte in a value used to fail with no variable name. [fix:cli]
- Log a transcript that the turn checks cannot stat or read, not only one they cannot open, so a check that passes for that reason is visible. [fix:hook]
- Show a status line PR lookup that `gh` ends with an unexpected exit or a signal as a failure, even when its message says there is no PR. Only exit 1 with that message means no PR. [fix:statusline] [#3442]
- Keep a bundle off under `llmenv export --scope` when another active scope disables it. The warning for a scope that is not active now says that every matching bundle fires. [fix:cli] [#3269]
- Treat a recall ledger or a session map that a crash cut inside a multi-byte character as corrupt. The ledger starts fresh and the map moves aside on the next write; before, every update was skipped. [fix:hook] [#3130]
- Name the cause of each cache entry that `llmenv doctor --gc` and `llmenv clean` could not read, and list each failed path once. An unreadable entry used to show with no reason. [fix:materialize] [#3441]
- Stop the stale index result notice when the pending result file is already gone. [fix:hook] [#3386]
- Read a marketplace manifest once for each plugin at export, so the marketplace name check and the plugin list come from the same file. [fix:plugins] [#3087]
- Count a stale config link that another process removed first as replaced, instead of failing `llmenv export`, and give no notice for a proxy pidfile temp that is already gone. [fix]
- Show the agent a notice from a detached job (memory store, session log record, consolidation, code index) on the next hook output. Before, a failed job only wrote a log line that the agent never saw. See [Notices from detached jobs](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#notices-from-detached-jobs). [feat:hook] [#3398]
- Tell the agent when the record of handled hook events cannot be saved, read, or parsed, when a detached store has no state folder, and when a denied tool call drops recalled memory. Each case was a log line only. [fix:hook] [#3399]
- Tell the agent when a hook skips consolidation, a web page store, a model switch record, the task reminder, or the session-end duplicate check, and when the code index job cannot report its result. Each case was a log line only. [fix:hook] [#3449]
- Treat any llmenv state file that a crash cut inside a multi-byte character as bad content, which each reader replaces, instead of an unreadable file that blocks later writes. [fix:hook] [#3445]
- Apply the same cut-character rule to the task nudge state, the session-end duplicate record, the MCP proxy pid and lock files, task files, and the `llmenv doctor` code index result. These reads now refuse a FIFO, a file over 4 MiB, and a link that points nowhere, with the fix in the error. [fix:hook] [#3457]
- Tell the agent when the repeat check or the stop reminder check is off for an unsafe session id, when a fetched page cannot be stored, when a transcript cannot be read, and when the recall ledger, agent config, or a detached job checkpoint has no state folder. Each case was a log line only. [fix:hook] [#3457]
- Tell the agent when the repeat check, the read cache, or the cd check is off for one call, when slow main recalls skip the extra memory recalls, when the resume notice stays on for an unknown engine version, and when the code index root check leaves a root out. Each case was a log line only. [fix:hook] [#3462]
- Tell the agent when a finished background job (memory store, session log record, consolidation, or code index) keeps its checkpoint, which makes a later session run the job again and then report that it gave up. [fix:hook] [#3465]
- Fail the TaskList redirect, `llmenv task done`, `llmenv task show --current` and `--next`, and task name lookup with the read error when one task file is corrupt. Before, the corrupt task was left out, so the list could read as empty, a parent could close over an open sub-task, and a task could read as not found. [fix:task] [#3471]
- Refuse a TaskUpdate that starts, closes, deletes, or notes a task of another conversation's session, with the same text as the `llmenv task` commands. Before, the native tool skipped the ownership check. The `llmenv task` commands and the TaskUpdate redirect now check the owner and change the task under one store lock. [fix:task] [#3478]
- Refuse `llmenv task session edit`, `note`, and `finish` for a session of another conversation unless `--other-session` names its owner. Before, `finish --abandon-open` took the tasks of another conversation's session. [fix:task] [#3478]
- Name the task note to add by hand when the `--other-session` note fails to save, and print it as data. Save that note before the command prints, so a closed stdout does not lose it. [fix:task] [#3478]
- Leave a session open when `session start --replace` fails to untag its tasks, so a retry finds it. A failed TaskUpdate for a store error no longer tells the agent to check the id. [fix:task] [#3478]
- Refuse `llmenv task add --session <id>` for a session of another conversation unless `--other-session` names its owner. The override is noted on the new task. [fix:task] [#3486]
- Refuse a new task in another conversation's session by default. A lone open session of another conversation no longer takes the task, and a caller with no conversation id is refused for an owned session. [fix:task] [#3480]
- Count a session that your engine process started as yours after a `/clear`, for the id-less session pick and the task write guards, as `llmenv task session start` already does. A caller with no conversation id is still refused, whatever its engine process id says. See [the task commands](https://phaedrus1992.github.io/llmenv/docs/commands#task). [fix:task] [#3905]
- Refuse `--parent` for a task in another session, because starting the child would change that session's task. [fix:task] [#3480]
- Record `llmenv task clear --other-session` on the owning session, which names the caller and the deleted tasks. The deleted tasks could not keep the note. [fix:task] [#3481]
- Refuse a delete of a task with no session unless the caller has an open session, and record the delete on the caller's session. A change to such a task now writes a note that names the caller. `TaskUpdate` and `llmenv task clear` follow the same rule. [fix:task] [#3586]
- Refuse `llmenv task session show` and `llmenv task session summary` with no id when the only open session belongs to another conversation. The refusal names the id argument to use. An explicit id still reads the session. [fix:task] [#3588]
- Record the caller on the session when `llmenv task session edit`, `note`, or `finish` uses `--other-session`, including a closed session. Before, no record named the caller. [fix:task] [#3596]
- Pick and check the session for a new task under the same store lock as the add, so an owner change cannot slip in between. [fix:hook] [#3589]
- Fail a parent change, or `llmenv task start`, when the parent chain loops or names a missing task. The error names the task and the fix. Before, the walk ended without an error. A sub-task with no parent also fails to start. A dangling parent now blocks the change until it is repaired. [fix:task] [#3591]
- Refuse `llmenv task start` of a task that a loop of done parent links blocks, and name the loop and its fix. Before, the loop looked like no blocker, and the task started. [fix:task] [#3601]
- Refuse `--parent` for a parent with no session, as `--child-of` already did. Before, `llmenv task add --parent` and `llmenv task edit --parent` accepted an owner-less parent, and starting the child then changed that parent. [fix:task] [#3593]
- Show `(unknown)`, not `(inactive)`, for a content scope whose folder cannot be read in `llmenv status scopes`. The scope still stays inactive, and the warning names the folder. [fix:status] [#3793]
- Order tasks and sessions by the time they name, not by the text of the time. The queue, the most recent task, the auth cache, and the session idle time now compare instants, and a stored time that cannot be read is logged with its fix. [fix:task] [#3796]
- Stop the MCP proxy without failing on a pid of another user, and remove a staging folder whose writer pid belongs to another user. [fix:mcp] [#3810]
- Show a visible notice when a session's `last_activity` cannot be read, and name the fix. `--replace` no longer blames your own session as another conversation's. [fix:task] [#3811]
- Log a bad stored timestamp once per process, not once per comparison during a sort. [fix:util] [#3812]
- Print a line on stderr when every auth cache entry is unreadable, so the session says that no account was inherited. The line names the cause and the fix. [fix:auth] [#3813]
- Name the record kind, such as `task created_at`, in the warning for a bad stored timestamp. [fix:util] [#3834]
- Print the count of skipped unreadable auth cache files at session start, and name the first one. A failed account or credential inject now prints a line too, not only a log record. [fix:auth] [#3842]
- Name the task, the bad value, and the count of tasks that share it, when a task with an unparseable `updated_at` wins the most-recent choice. The warning logs once per task and value. [fix:task] [#3843]

### Security

- Update `rustls-webpki` and `webpki-root-certs` to clear RUSTSEC-2026-0382 and RUSTSEC-2026-0383, which accept distrusted certificate intermediates. [chore:deps]

## [3.13.0] - 2026-10-20

3.13.0 adds onboarding from a scan of your repositories, one cleanup command, and an opencode adapter updated for opencode 2.x.
It also scopes memory recall to the session's project, hardens the hooks and the codebase-memory guard, and replaces many silent failures with notices that name the cause and the fix.

**Breaking changes.**
The opencode adapter is updated for opencode 2.x (#2840).
Its plugin uses the opencode 2.0 plugin API, which opencode 1.x cannot load, so llmenv no longer supports opencode 1.x (#2840).
The MCP HTTP client ignores the proxy variables, so an MCP server reachable only through a proxy no longer works (#2484).
`llmenv setup --no-launch` on a configured machine merges instead of replacing `config.yaml` (#2789).
codebase-memory allowed roots are no longer recorded automatically, and the `index_repository` guard denies a relative `repo_path` (#2916).
A grant store from an earlier llmenv keeps its old roots until you delete or edit `<cache dir>/allowed_roots` (#2916).

**Onboarding.**
`llmenv setup --scan` and `llmenv setup --tools` print the evidence and the tools that onboarding can use (#2785, #2791).
The `setup-llmenv` skill writes a plan, and `llmenv setup --apply` applies it with a yes for each change (#2786, #2788).
llmenv ships bundles for common languages and platforms, and `llmenv setup` on a configured machine merges by default (#2787, #2789).

**Cleanup.**
`llmenv clean` replaces `llmenv prune` and `llmenv doctor --gc`, which are deprecated (#2917).
It sweeps the state temp folder by age, rotates the session log, and keeps entries with a future mtime (#2814, #2816, #2836, #2860).

**opencode 2.x.**
The opencode adapter is updated for opencode 2.x, so llmenv hooks run on opencode again (#2840, #2841).
The plugin, rule files, agents, permissions, and skill scope follow the 2.x formats, and each client gets its own background server (#2842, #2843, #2844, #2845, #2846).

**Memory recall.**
Recall reads the session's project plus the topics in `global_topics`, so other projects' facts stay out of a session (#2950, #2765, #2938, #2911).
The session wake-up includes the project's own memories (#2756).
A tool failure recalls only memories that share a word or an error code with the error (#2910, #2921, #2755).
`llmenv doctor` reports the recall failure rate (#2919).

**codebase-memory.**
The floor is now codebase-memory-mcp 0.12.0 (#2853).
Allowed roots come only from `allowed_roots`, and the `index_repository` guard reads the roots of the entry that serves the session (#2916, #2922).

**Hooks and the commit gate.**
The commit gate sees a commit behind `eval`, `sh -c`, `timeout`, `env`, and the other wrappers, and it denies a commit that it cannot check (#2627, #2542, #2630, #2747).
Each subagent keeps its own hook state, and hook state files are locked for each update (#2936, #2901, #2678).

**Security.**
The MCP HTTP client ignores the proxy variables, and an MCP reply larger than 8 MiB is an error (#2484, #2960).
llmenv runs its helper programs from absolute `PATH` folders only, and its state writes refuse a symlink (#2932, #2948, #2599, #2686, #2685).
A FIFO or an oversized file in place of a config, a marker, or a bundle file is refused at once (#2945, #2942, #2933).
`rustls` is updated for four advisories.

**Errors that reach the agent.**
Hook, memory, and task failures reach the agent as notices with the cause and the fix (#2664, #2729, #2736, #2751, #2868).
A corrupt or unreadable task, session, or state file is named instead of read as empty (#2628, #2658, #2665).
A non-UTF-8 environment variable fails with an error that names it (#2600, #2607, #2644, #2645).

### Added

- When llmenv cannot connect to an MCP server or the umans usage API and `HTTPS_PROXY`, `HTTP_PROXY`, or `ALL_PROXY` is set, the error names the variable, because llmenv sends these requests without a proxy. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp#memory-backend-memory) (#2884) [feat:mcp]
- `llmenv setup --scan ROOT...` prints the repositories under the roots as JSON evidence for onboarding: top-level names, workflow names, and a fixed set of manifest keys. It reads no source, runs no repository script, and writes nothing. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#setup---scan) (#2785) [feat:cli]
- `llmenv setup --tools` prints the tools that onboarding can suggest, with the binary found on `PATH` for each. ICM and codebase-memory-mcp come first. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#setup---tools) (#2791) [feat:cli]
- `llmenv clean` is the one cleanup command. It removes the stale cache folders that `prune` removed, then runs the age-based sweeps that `doctor --gc` ran, and `--dry-run` lists every item from both. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#clean) (#2917) [feat:cli]
- `llmenv task list` is an alias of `llmenv task ls`, `llmenv task session list` of `llmenv task session ls`, and `llmenv memory ls` of `llmenv memory list` (#2905) [feat:task]
- At session start, llmenv adds a one-line hint, at most once a UTC day, when `state/tmp` holds entries older than the cache retention. The hint gives the count, the size, and `llmenv clean` (#2815) [feat:hooks]
- A resume after the prompt cache expired shows you a one-line notice when the cache rewrite costs at least 0.50 USD. The agent does not see it. See [configuration](https://phaedrus1992.github.io/llmenv/docs/configuration) (#2496) [feat:hooks]
- `llmenv doctor` prints a `Memory recall:` section with the failure rate of the last 200 adaptive recall calls. It warns above 20% failed and says the memory server is stuck when the last 10 calls all failed, with no network call. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#doctor) (#2919) [feat:doctor]
- `llmenv setup --apply PLAN` applies an onboarding plan. It asks for a yes for the plan, for each permission allow, hook, MCP server, and feature entry, and for the `config.yaml` lines. It needs a terminal, creates only absent files, and adds to `config.yaml` without re-serializing it. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#setup---apply) (#2788) [feat:setup]
- llmenv ships bundles for Rust, Python, Go, C and C++, Objective-C, PowerShell, web, macOS, Docker, Kubernetes, and CMake. `llmenv setup --bundles` lists them, and an onboarding plan adds one with `shipped: true`; each allow, hook, and environment variable in it still needs a yes. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#setup---bundles) (#2787) [feat:bundles]

### Changed

- The `setup-llmenv` skill proposes bundles from a scan of your repositories, each with its evidence, and suggests tools with ICM and codebase-memory-mcp first. It shows the whole plan before it writes. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#setup) (#2786) [feat:cli]
- The `llmenv clean` sweep of the state temp folder now removes old entries inside Claude Code's `claude-<uid>` TMPDIR root, judged by their own age. The root itself is still kept (#2836) [feat:materialize]
- The codebase-memory-mcp floor is now 0.12.0, and `llmenv doctor` warns below it. The docs say a repo indexed from the CLI is not watched, and that 0.12.0 changes the index format from 1 to 2 (#2853) [fix:mcp]
- **BREAKING:** llmenv no longer records codebase-memory allowed roots. Roots come only from `allowed_roots`, and an empty grant store means unconfined. `llmenv doctor` and the SessionStart notice print the `codebase-memory-mcp allow-root` command for you to run. The `index_repository` guard denies a call while the recorded roots cannot be read, and denies a relative `repo_path`. A grant store from an earlier llmenv still holds the old roots. Delete `<cache dir>/allowed_roots` to return to unconfined indexing, or edit it to keep some. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp) (#2916) [fix:mcp]
- Adaptive recall skips its keyword and topic fanouts when the project and global-topic recalls already fill the byte budget, so a full turn sends fewer recall calls with the same memories. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp#adaptive-recall-added-in-v3120) (#2920) [perf:hook]
- After a tool error, llmenv injects a memory only when its summary or keywords share a distinctive word or an error code with the error, so an unrelated best match no longer shows up. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp#adaptive-recall-added-in-v3120) (#2921) [feat:hook]
- **BREAKING:** `llmenv setup` on a machine with a config offers a merge by default: it keeps every file and lets the onboarding plan add what is new. Reset is a second choice, and `--no-launch` takes the merge instead of replacing `config.yaml`. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#setup) (#2789) [feat:setup]
- The `setup-llmenv` skill writes a plan instead of config files, and asks you to run `llmenv setup --apply` on it in a terminal. A plan can add scope entries, so a new bundle can fire. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#setup---apply) (#2788) [feat:setup]

### Deprecated

- `llmenv prune` and `llmenv doctor --gc`. Use `llmenv clean`. `prune` now runs all of `clean`; `doctor --gc` keeps its own sweeps for now. Both print a deprecation line. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#deprecated-commands) (#2917) [feat:cli]

### Removed

- **BREAKING:** Support for opencode 1.x. The opencode adapter is updated for opencode 2.x, and its plugin uses the opencode 2.0 plugin API, which opencode 1.x cannot load. `llmenv doctor` reports an older opencode as unsupported. See [engines](https://phaedrus1992.github.io/llmenv/docs/engines#the-opencode-adapter) (#2840) [fix:adapter]
- The task tracker no longer redirects opencode's `todowrite` tool: opencode 2.x has no todo tool, and llmenv no longer supports opencode 1.x (#2846) [fix:hook]

### Fixed

- Split a failure-recall token at the combining mark that a letter such as `İ` lowercases to, so a token never holds a non-word character. [#3021]
- opencode 2.x loads the llmenv plugin again: 2.0 refused the 1.x-style plugin, so no llmenv hook ran on opencode. The new plugin runs a hook only for the tools its matcher names, sends the Claude Code tool names, argument keys, and session id, blocks on exit code 2 or a `deny` decision, and shows the error of a hook that cannot run. A rewritten input reaches the hooks after the rewrite, a timed-out hook is stopped with its children, the llmenv gate fails closed, `Stop` hook text reaches the next request, and the config guard checks `patch` edits. The update for 2.x drops opencode 1.x support, and `llmenv doctor` reports an older opencode as unsupported. See [engines](https://phaedrus1992.github.io/llmenv/docs/engines#the-opencode-adapter) (#2840, #2841) [fix:adapter]
- opencode 2.x loads llmenv rule files again: `instructions` lists each rule by its absolute path, because opencode 2.0 resolves a relative entry from the project folder and loaded a project's own `rules/<x>.md` in its place (#2842) [fix:adapter]
- opencode sessions no longer load the skills in `~/.claude` and a project `.claude` folder, outside llmenv's scope rules. `llmenv doctor` warns about `~/.agents/skills`, which opencode 2.x always loads (#2843) [fix:adapter]
- opencode shows plugin and bundle agents as agents again, not as slash commands: llmenv writes them to `agents/`. A bundle command is now listed one time, by its own name, not also as `__bundle_<name>` (#2844) [fix:adapter]
- An opencode client started in an llmenv shell no longer attaches to the shared opencode background server, which can run with another scope's config: llmenv writes a `service.json` that gives each client its own server. opencode also gets `TMPDIR`, `TMP`, and `TEMP` in llmenv's state folder, as Claude Code does (#2845) [fix:adapter]
- opencode permission rules follow opencode 2.x: llmenv writes the ordered `permissions` list, maps `Bash` to `shell` and `Task` to `subagent`, and drops `LS` and `TodoWrite` rules, which name tools 2.x removed. A scoped `WebFetch` or `WebSearch` rule now renders instead of failing. A `native_permissions.opencode` rule with text after its closing `)` is an error, where the text was dropped. See [engines](https://phaedrus1992.github.io/llmenv/docs/engines#the-neutral-tool-vocabulary) (#2846) [fix:adapter]
- The task nudges tell the agent when they cannot run: a payload with no session id, a nudge state that cannot be saved, or a corrupt state, which is now reset on disk so the notice does not repeat. The commit gate denies a shell call with no string `command` instead of letting it pass unchecked, also while the state directory cannot be resolved. The end of a turn says when the task store cannot be read, and a commit deny names the cause. On opencode the commit gate runs again: the 2.x plugin had dropped its `pre_tool_use` hook when codebase-memory was not wired. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task-nudges-added-in-v3120) (#2536) [fix:hook]
- macOS keychain calls can no longer hang llmenv on a locked keychain. The credential read waits at most 120 s, and tells you at the terminal to answer the macOS prompt. The credential write waits at most 120 s too, and the delete in `llmenv clean` at most 10 s. A timeout names the keychain item and says to unlock the keychain (#2892) [fix:auth]
- A memory recall across all projects no longer returns the scope-context records of other projects, which named their tags and bundles as if they were this project's (#2938) [fix:hook]
- `llmenv doctor` checks only the `features.memory` and `features.codebase_memory` entries that are active in the current scopes, including the entries that bundles declare. An inactive entry no longer asks for `icm`, `mcp-proxy`, `codebase-memory-mcp`, or `ANTHROPIC_MODEL`, and the SessionStart health probe now checks a codebase-memory server that only a bundle declares (#2944) [fix:cli]
- A FIFO or an oversized file in a bundle, a plugin, a plugin marketplace manifest, the task folder, the merge cache, the throttle state, another llmenv state file (hook, statusline, sync, and session state), or `.claude.json` no longer hangs llmenv or fills its memory. The read refuses it at once and names the file, or skips it with a notice where llmenv already skips a bad file. The session log count streams the log instead of reading it whole (#2945) [fix:paths]
- llmenv follows a `.llmenv.yaml` link only while its target stays inside the folder that holds the marker. A cloned repository can no longer point the marker at a file outside it, or at a network path that blocks the read. A dotfile link inside `$HOME` still works. A failed marker read names the step and the link target. See [Project markers](https://phaedrus1992.github.io/llmenv/docs/configuration#project-markers) (#2946) [fix:scope]
- `auto_prune` now checks and prunes the same memory entry: the active one, from `config.yaml` or a firing bundle. A bundle entry with `auto_prune: true` now runs, and with `--scope` the prune can no longer forget records on a server whose entry did not ask for it. The pass no longer prints its summary into the `llmenv export` output that the shell evaluates, and prune keeps a memory whose importance it does not know instead of forgetting it. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#memory) (#2947) [fix:memory]
- llmenv runs `git`, the statusline's `gh`, and the network and SSID scope detectors (`route`, `arp`, `ip`, `networksetup`, `ipconfig`, `iw`, `nmcli`, `netsh`) from an absolute `PATH` folder only, and gives `mcp-proxy` the absolute path of `icm`. A program that is on `PATH` but cannot be run is named as such, with `chmod +x` as the fix. A copy that a cloned repository holds in a relative `PATH` folder such as `.` can no longer run in their place. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#a-program-is-reported-as-not-found) (#2948) [fix:paths]
- The fold of old transcript folders into the durable store reaches every subfolder through the folder it already holds open, so a folder swapped for a symlink during the fold can no longer redirect it. A transcript older than its durable copy is removed, a rename error other than a move across file systems is reported instead of a copy attempt, and the entries that keep the folder from becoming a link are named (#2949) [fix:materialize]
- The per-prompt memory recall reads the session's project plus the topics in the new `features.memory` field `global_topics`, default `preferences` and `errors-resolved`. The keyword and related-topic recalls read the session's project only. A recall no longer reads every topic of every project, which put the facts of other projects into a session. See [configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresmemory) (#2950) [fix:hook]
- Consolidation stores a rule again when only a rule of the old shared `llmenv-consolidation` topic matches it, because no recall reads that topic. With two active memory entries, consolidation uses neither entry's settings. See [configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#post-session-consolidation) (#2950) [fix:memory]
- `llmenv doctor` and the task resume context stop a local git query after 5 s, so a git on a stuck mount no longer hangs them (#2953) [fix:cli]
- A subagent call with no `tool_use_id` no longer takes the queue entry of another subagent, so each subagent gets the memories of its own task (#2953) [fix:hook]
- The `cd` advisory fires only when a command ends with `cd`, and its text no longer says that Claude Code resets the working directory. `cd /x && cargo test` gets no advisory. See [configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featurescd_guard) (#2900) [fix:hook]
- The `cd` advisory reads a trailing `cd` in a `{ }` group, an `if` or loop body, or an `eval` as a change of directory, and a trailing `cd` in a `( )` subshell or a `$( )` substitution as none (#2937) [fix:hook]
- llmenv no longer finds a program in a relative `PATH` folder such as `.` when it checks for an engine, `icm`, `mcp-proxy`, or `uvx`, and it starts `mcp-proxy`, `uvx`, `claude`, `crush`, `lsof`, `codebase-memory-mcp`, and a stdio MCP server by its absolute path. This covers the `claude --version` that `llmenv export` runs at each shell prompt. `llmenv doctor` names the relative `PATH` folders that it skips. A file planted in the current folder can no longer stand in for one of them (#2932) [fix:mcp]
- `llmenv doctor` says that codebase-memory indexing is unconfined when no allowed root is recorded, instead of an empty root list (#2928) [fix:mcp]
- The `index_repository` guard reads the allowed roots of the `codebase_memory` entry that serves the session, not of every entry, so a call that an unconfined server accepts is no longer denied because another entry is confined. When no entry's tags are active, every entry still counts. An entry that only a bundle declares now bounds the roots too; before, the guard saw no entry and let every path pass (#2922) [fix:mcp]
- A FIFO or a file larger than 1 MiB in place of a bundle `AGENTS.md` or `bundle.yaml` fails the merge with an error that names the file, instead of a merge that hangs or reads without a limit. A link to a bundle file is still followed, and a link to a missing file is an error. Bundle `rules/*.md` files have the same limit. See [bundle](https://phaedrus1992.github.io/llmenv/docs/configuration#bundle) (#2933) [fix:merge]
- A `memory` entry whose `when` tags are inactive no longer starts `auto_prune` against the active memory backend, and the built-in `llmenv` skill names the memory and codebase-memory references only when this scope runs their server (#2941) [fix:memory]
- A FIFO or an oversized file in place of `config.yaml` (limit 4 MiB) or a project `.llmenv.yaml` (limit 64 KiB) no longer hangs llmenv or reads without a limit. The config load fails at once with an error that names the file, and a bad marker falls back to the folder defaults with an error. A skill folder file over 64 MiB fails the skill copy, and the transcript move between file systems streams the file instead of reading it into memory. See [configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#project-markers) (#2942) [fix:config]
- `llmenv doctor --gc` exits non-zero when a sweep fails, as `llmenv clean` does, and `llmenv clean --plugin-cache` no longer reports a plugin cache folder that does not exist as removed. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#clean) (#2917) [fix:cli]
- `llmenv login` no longer accepts a `CLAUDE_CONFIG_DIR` that leaves the adapter root through `..`, and the cache-root checks treat a new file under a link that leaves the root as outside it (#2917) [fix:cli]
- The codebase-memory and uv install commands that `llmenv setup --tools` prints download the script and print the command to run it, instead of running it after a pager that cannot stop it. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#setup---tools) (#2791) [fix:cli]
- A rule file whose front matter block is empty (`---` then `---`) no longer puts the fences into the rule text, and a hook command such as `$/x` is no longer taken as a path under a variable (#2933) [fix:merge]
- A `.llmenv.yaml` that cannot be read now shows an agent notice with the fix, because the engine drops hook stderr, and an error from a file write names the file (#2942) [fix:config]
- The SessionStart context names the config path and `llmenv validate` when the config does not load, and the project lookup that hooks wait for stops after 5 seconds, and the memory proxy check treats a failed `ps` as an error instead of a stopped proxy. A hook command path such as `<cache>/../x.sh` is no longer taken as inside the cache folder (#2923) [fix:hook]
- Repeat-call detection keeps one counter for each subagent. Parallel subagents that each make the same call one time no longer get a stuck-loop advisory. See [configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresrepeat_detect) (#2901) [fix:hook]
- A subagent keeps its own `read_once` cache, `read_before_edit` record, slippage counters, and task-nudge state. A subagent no longer gets the "already read" reply for a file only its parent read. See [read_once](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresread_once) (#2936) [fix:hook]
- A background job whose working directory is gone is no longer retried, with an error, at every session start. The session start deletes its checkpoint and shows one notice that names the job. A job whose start fails now uses up one of its 3 attempts, so it no longer runs at every session start. See [background work](https://phaedrus1992.github.io/llmenv/docs/mcp#background-work-request-ids-and-checkpoints-added-in-v3120) (#2912) [fix:hook]
- A fetched web page is stored with the project of the session, and a recall across all projects leaves fetched pages out, so a page from one project no longer fills the recall of another. See [fetched pages](https://phaedrus1992.github.io/llmenv/docs/mcp#fetched-pages-added-in-v320) (#2911) [fix:hook]
- `llmenv task session start` after a `/clear` or a compaction resumes the one open session that this conversation or engine process started, instead of an error that asks for `--resume`. Two or more such sessions still give the error. See [task sessions](https://phaedrus1992.github.io/llmenv/docs/commands#task-sessions-905) (#2904) [fix:task]
- A hook message that went to stderr now reaches the agent as a notice: the deprecated `filePath` key, a session with no ICM transcript, and a subagent start with no usable agent id (#2818) [fix:hook]
- A notice longer than 1000 characters keeps its `Fix:` line. Only the cause is cut (#2820) [fix:hook]
- `llmenv clean` sweeps the state temp folder (`state/tmp`) by age, and skips an entry that a process has open. It stops with a fix when `lsof` cannot run (#2814) [fix:materialize]
- The session log rotates at 64 MiB and keeps three rotated files. `llmenv clean` removes rotations older than the cache retention (#2816) [fix:hook]
- The task-tracking rules say the tracker has no MCP tool, and name the Bash command. Agents stop calling `mcp__llmenv__task_session` (#2827) [fix:task]
- A stateless recall at the start of a turn, with no session id under adaptive recall, scopes to the session project. Before, it searched every project's memories (#2765) [fix:hook]
- A scope recall that the output budget cuts short leaves a notice that names the count of skipped recalls, instead of dropping them silently (#2766) [fix:hook]
- A failed first session-start update to the recall ledger leaves a notice for the agent, even when no context reset was requested (#2767) [fix:hook]
- A working directory with no name, such as `/`, fails the project lookup with an error. Before, the recall ran with no project scope (#2768) [fix:mcp]
- A plugin or marketplace clone with no `.git` after sync fails with an error, instead of caching with no commit hash (#2750) [fix:adapter]
- An external plugin that is not fetched, whose payload lookup fails, or whose marketplace manifest cannot be read is not loaded. The agent gets a notice with the fix. Before, it loaded with no install path (#2750) [fix:cli]
- The task commit gate sees a commit behind `eval`, `env -S`, `sh -c`, `bash -c`, `timeout`, `env`, `nice`, `sudo`, `xargs`, `stdbuf`, `setsid`, `flock`, and the other wrappers, with their options and long options. `timeout --signal KILL 60 git commit` and `env -S 'git commit'` are denied like a plain `git commit`. Nested `eval` and `sh -c` count toward the substitution depth limit, so a long chain fails closed instead of growing the hook stack. The slippage check sees writes behind the same wrappers (#2627, #2542) [fix:hook]
- The task commit gate denies a commit that it cannot check. That covers a state directory that cannot be resolved, a payload with no session id, a nudge state file that cannot be read or saved, and a task store that cannot be read. The deny names the cause and the fix, instead of allowing the commit (#2630) [fix:hook]
- Session reminders say that the task store cannot be read, instead of reporting that no session is open or that a session has no tasks. `llmenv task session summary`, `llmenv task session show`, `llmenv task ls --all`, and `llmenv task show current` fail with an error when a task file cannot be read (#2608) [fix:task]
- A non-UTF-8 `LLMENV_CONFIG_DIR`, `LLMENV_STATE_DIR`, or `HOME` that the resolved path reads fails with an error that names the variable. A non-UTF-8 `CLAUDE_CODE_VERSION` is logged and ignored in the hook, so the hook does not stop. `llmenv doctor` warns about a non-UTF-8 token-efficiency variable (#2607) [fix:cli]
- A non-UTF-8 `CLAUDE_CODE_SESSION_ID` or `CLAUDE_PID` stops a `llmenv task` command with an error that names the variable. Before, it was logged and read as unset. See [troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#an-error-says-an-environment-variable-is-not-valid-utf-8) (#2644) [fix:task]
- The codebase-memory health notice says the server did not answer yet, and asks for one `list_projects` call before the kill step. Before, it said the graph tools do not work, and the agent skipped them for the session (#2639) [fix:hook]
- The adaptive recall scope fallback stops at the first failed call, and runs once per session instead of on every turn. The failure log keeps the full error chain (#2897) [fix:hook]
- A tool failure with no memory-worthy signal, such as exit 127 or a script parse error, runs no recall. The all-projects failure recall is removed, so a typo no longer injects notes from other projects (#2910) [fix:hook]
- Recall keywords and session metadata include the bundles that a top-level `bundle:` entry fires, and `CLAUDE_CODE_VERSION` is set from `claude --version` at materialize. Before, both were empty for those configs (#2898) [fix:hook]
- A hook call with no notes no longer writes an error line to the log (#2899) [fix:hook]
- `llmenv doctor` skips a token-efficiency check that reads a non-UTF-8 variable and says its result is unknown. Before, it could report Pass from the value in `settings.json` (#2643) [fix:doctor]
- A path that starts with `~` stops with an error that names `HOME` when `HOME` is not UTF-8. Before, the path stayed unexpanded with no message (#2645) [fix:paths]
- An unknown hook event, or hook input that does not parse, reaches the agent as a notice on stdout. Before, the message went to stderr, which the agent never reads (#2748) [fix:hook]
- The `pr` status-line widget shows `pr: unreadable` when the branch cannot be read. Before, it hid itself (#2749) [fix:statusline]
- A corrupt job checkpoint is named in the error when the job's stdin is also unusable. Before, the checkpoint was dropped with no log (#2779) [fix:hook]
- A plugin missing from its marketplace manifest is dropped, with a notice for the agent. Before, it loaded from the marketplace clone at a path that could be wrong (#2780) [fix:adapter]
- The omitted-memories notice reaches the agent outside the ICM memory block. Before, it sat under the ICM memory header (#2764) [fix:hook]
- A `~` at the start of `features.codebase_memory` `index_path` expands to `HOME` before the server and the indexer read it. Before, the path was read as a relative directory name. With `HOME` unknown and `index_path` unset, the error asks for `index_path` (#2651) [fix:config]
- A failed removal of a stale proxy pidfile or a staging directory is logged with its path. Before, the failure left no log line, and the proxy reported that it had cleared the pidfile (#2629) [fix:mcp]
- An unreadable `transcript-sessions.json` no longer erases its stored session mappings. The record fails with an error that names the file. A missing or corrupt file still starts empty (#2612) [fix:session-log]
- `llmenv upgrade` shows the start of the GitHub error body. A 403 names the rate limit, and a 404 on the stable track suggests `--track beta` (#2611) [fix:upgrade]
- The statusline shows `throttle unreadable` when `throttle.json` exists but cannot be read or parsed. Before, it showed throttling as off (#2609) [fix:throttle]
- An unreadable session map no longer starts an ICM transcript that cannot be linked, which left one orphan per launch. A corrupt `transcript-sessions.json` is moved to `transcript-sessions.json.corrupt` before the next write, so its other mappings survive. The features-skipped notice now reaches the agent on the deny and error paths too (#2658) [fix:session]
- `llmenv task session show` and `llmenv task session summary` name a corrupt session file with its path. Before, they reported no session was found. The Stop reminder names an unreadable session file instead of silently dropping its tasks (#2628) [fix:task]
- A failed removal of a temp, probe, result, or stale lock file is logged with its path. Read failures in the slippage and stop-dedupe state log at error level, which the default log filter shows. A file at a content-hash folder path is no longer reused as a cached folder (#2657) [fix:hook]
- A non-UTF-8 `EDITOR`, `VISUAL`, `SHELL`, `BASH_COMPLETION_USER_DIR`, or `ZSH_CUSTOM` fails with an error that names the variable. The statusline, color, icon, and MCP root reads log a non-UTF-8 value and then treat it as unset. Before, they used the default with no message. A non-UTF-8 `HOME` no longer puts U+FFFD into an MCP root path (#2600) [fix:env]
- The Stop reminder says that the project cannot be resolved, instead of showing no wip tasks. A session map that cannot be read is an error, not an empty map, so a lookup no longer misses a session silently (#2658, #2628) [fix:task]
- `llmenv validate` and `llmenv doctor` warn about a top-level config key that llmenv does not read, and name the key. For `host`, `user`, `network`, and `content`, the warning says to move the block under `scope`. Before, `validate` reported the config as valid while the block did nothing. The key is printed with bidi and zero-width characters escaped. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands#validate) (#2669) [fix:config]
- A failed write of the session map no longer starts an ICM transcript that cannot be linked, and a transient ICM outage no longer replaces a valid transcript link. Only a "session not found" reply starts a new transcript. Two hooks that write the map at the same time no longer move each other's map aside (#2667) [fix:hook]
- A bundle that fails to resolve, or whose `bundle.yaml` cannot be read, tells the agent that its bundle features are off. A state directory that cannot be resolved no longer writes `transcript-sessions.json` into the project. Transcripts that are on with no MCP client log an error (#2668) [fix:hook]
- Credential and auth entry failures, login injection, host, user, and directory detection for scopes, project marker reads, throttle resolution, upgrade cleanup, task and session file reads, state and cache writes, `/resume` and prompt-history inheritance, and a failed consolidation kill log at error level, which the default log filter shows. Before, they logged at warn level or not at all. A failure to start `git` during sync and a failed hook payload parse show too (#2666) [fix:log]
- A path that starts with `~` fails with an error that names `HOME` when `HOME` is unset or empty. Before, it resolved against the working directory. This covers `cache.cache_dir`, `LLMENV_CONFIG_DIR`, and `LLMENV_STATE_DIR` (#2679) [fix:paths]
- A bare file name is refused by the owner-only atomic write, so the file no longer lands in the working directory. `llmenv doctor` reports a failure to start `git` as a failed check, not as "not a git repository" (#2680) [fix:paths]
- Session logs, session locks, the task store lock, and the proxy pidfile refuse a symlink at their final path, and a non-hardened log directory that is a symlink or owned by another user is refused (#2599) [fix:hook]
- Hook state files (read-once cache, repeat detection, slippage stats, Stop reminder dedupe, task nudges) are locked for each read-change-save, so two hooks that run at once cannot lose an update (#2678) [fix:hook]
- A corrupt session file is reported by the task reminders, `llmenv task ls`, `llmenv task session ls`, `llmenv task show current`, and the caller's session lookup, instead of dropping its tasks without a word (#2665) [fix:task]
- A leading `~` in `codebase_memory` `index_path` is expanded before llmenv starts the indexer or reads the cache folder. Before, a literal `~` could reach the indexer as a directory name (#2689) [fix:hook]
- A failed `git` start no longer changes the memory project scope or drops the branch from the task resume context. Session start and turn start skip memory recall and tell the agent why, instead of recalling every project's memories. The task redirect denies with the git error (#2688) [fix:memory]
- The status line shows `tasks: unreadable` when a session or task file cannot be read. Before, it looked like no open session or a lower count (#2687) [fix:statusline]
- Owner-only writes refuse a symlink at the target, so the throttle cache, the statusline caches, the doctor probe, skill files, and adapter outputs no longer write through one. A generated output path that is a symlink now fails with an error. The transcripts marker and the upgrade temp and backup files refuse a symlink too (#2686) [fix:paths]
- The MCP proxy and hook log directory is opened once and checked by its file descriptor. This closes a race where the parent directory could be swapped for a symlink during log rotation (#2685) [fix:mcp]
- A failed git read no longer looks like a clean tree or like no unpushed commits. `llmenv sync` reports the git error instead (#2700) [fix:sync]
- A session activity update that cannot load its session now returns an error. The task change is already saved, so the command still succeeds (#2699) [fix:task]
- A throttle that cannot be resolved no longer shows throttling as off. Two entries active at once show `throttle conflict` (#2698, #2708) [fix:statusline]
- A codebase-memory index skipped because `index_path` cannot be expanded now tells the agent at session start. Before, only the error log recorded the skip (#2697) [fix:hook]
- A set `origin` URL with no readable repo name is an error that names the URL, with credentials masked. Before, the session fell back to the folder name with no message (#2701) [fix:memory]
- The codebase-memory index checkpoint opens only when the `llmenv` executable path is known. Before, an unknown path left the checkpoint open, and every SessionStart ran the index again (#2696) [fix:hook]
- A bad tag fails the hook before the session-start notices are built. Before, it dropped the codebase-memory notices (#2709) [fix:hook]
- Recall logs the reason and injects nothing when the session recall ledger cannot be read. Before, an unreadable ledger or a busy lock read as empty, and recall repeated records already sent (#2711) [fix:hook]
- An invalid or unreadable `llmenv-status.json`, and an unreadable entry during stale-session pruning, are logged at error level. Before, both were silent (#2712) [fix:statusline]
- A tool error that cannot be written to the recall ledger is logged. Before, the error record was dropped with no message [fix:hook]
- The statusline prints `status unreadable` when `llmenv-status.json` exists but cannot be read or parsed. Before, its widgets were blank, the same as no data [fix:statusline]
- The read-once cache and repeat-detect state are not overwritten after a read error. Before, an unreadable file was replaced with an empty state [fix:hook]
- A resumed background job whose `llmenv` executable path cannot be resolved is logged and gives up after the attempt cap. Before, it retried on every session [fix:hook]
- Hook notices are kept when a state directory, config path, tokio runtime, or dedup snapshot lookup fails. Before, the failure dropped the notices [fix:hook]
- A hook step that fails no longer drops the turn digest or a post-tool nudge that was already computed. The Stop reminder logs and skips a missing state directory instead of dropping the Stop output (#2730) [fix:hook]
- Unreadable entries in project config discovery, the ReadOnce status, cache cleanup, the status size estimate, and the `llmenv doctor` version skew check are logged with their directory path. The ReadOnce status counts them as skipped, and shows them when no session file can be read (#2718) [fix:cli]
- A git read failure shows git's error text instead of "no remote", "not a git repo", or "ref cannot be resolved". `llmenv doctor` reports an unreadable HEAD in a marketplace clone instead of skipping the pin check, and says the git remote is "configured", not "reachable". The statusline shows "branch: unreadable" when HEAD exists but cannot be read, and reads a relative submodule `gitdir:` pointer from the `.git` file (#2710) [fix:cli]
- Hook output tells the agent when memory or recall state is lost: a failed memory step, a failed recall call, a failed ledger reset, a skipped recall, an unsaved or corrupt ledger, a skipped task reminder, and an unreadable agent config that is rebuilt. Bundle-feature notices use the same channel. See [llmenv notices](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#the-agent-sees-an-llmenv-notice) (#2664, #2729) [fix:hook]
- Hook failures reach the agent as a notice with the cause and a fix. That covers unreadable hook input, an unreadable state file, a missing state directory, and a failed memory call, which were only logged before (#2736) [fix:hook]
- A failed memory action no longer drops the text of the other actions in the same recall (#2736) [fix:recall]
- Unreadable task files and directory entries are reported to the agent. A task that the listing skips no longer vanishes from task lists and resume lookup without a notice (#2738) [fix:task]
- `git_branch` reports an unexpected git failure, such as a dubious ownership error, instead of reporting that there is no branch (#2737) [fix:git]
- Memory failure text no longer includes the MCP server URL. A URL with credentials or a query token stays out of the agent's context [fix:mcp]
- Agent notices are cleaned of control and bidirectional characters, and each is capped at 1000 characters, when it is recorded [fix:notice]
- A failed memory action is logged at error level as well as sent to the agent [fix:recall]
- A failed `which` lookup is logged at error level, so `llmenv regenerate` and `llmenv doctor` show the cause instead of reporting the binary as missing (#2737) [fix:adapter]
- A plugin sync fails when `git reset --hard` cannot run, instead of reporting the old checkout as synced (#2737) [fix:plugins]
- A failed clear or save of the stop reminder state reaches the agent, and an unreadable agent config is reported with a notice [fix:hook]
- Detached recorders, the ICM store, consolidation, and the checkpoint spawner log a missing state directory instead of dropping it [fix:hook]
- The session start wake-up includes the session project's own memories. Before, it held only global memories, because the icm budget filled with them first. A memory that icm cut short is dropped whole, not shown half-written (#2756) [fix:memory]
- Failure recall ranks the session project's memories before other projects' memories. The shared `errors-resolved` fixes still come from every project (#2755) [fix:recall]
- Allow `icm_memory_related` in the read-only ICM tier, so the agent no longer gets a permission prompt for it (#2758) [fix:adapter]
- The ICM memory header wraps only ICM memory. llmenv notices, such as the `cd` advisory and the repeat warning, go out without it (#2754) [fix:hook]
- Recall and agent config notices name the cause and the fix (#2751) [fix:hook]
- `llmenv doctor` warns when it cannot parse the codebase-memory-mcp version, instead of passing the 0.12.0 floor check with no word (#2864) [fix:doctor]
- A context reset whose recall ledger save fails now gives the reset-undone notice. Before, the agent was not told the reset was lost (#2863) [fix:hook]
- The session log reaper logs a log file that it cannot stat, instead of skipping it with no word (#2862) [fix:hook]
- An unreadable or corrupt merge cache is logged and noticed with its path and the fix. Before, it read as a cache miss and the merge was rebuilt on every run (#2861) [fix:materialize]
- Cache GC and prune keep an entry whose mtime is in the future, go on past a folder they cannot read, skip a file that vanishes during the scan, and match non-UTF-8 folder names. Before, a clock that moved backward deleted live data, and one bad folder stopped the whole pass (#2860, #2859, #2835) [fix:materialize]
- `cache_retention_hours: null` turns age-based GC off, as the docs say. Before, it used 168 hours (#2829) [fix:config]
- The `state/tmp` sweep stops `lsof` after 60 seconds and names a hung network mount in the fix, instead of hanging `llmenv doctor --gc` (#2832) [fix:materialize]
- State-file pruning failures, throttle hook failures, a failed repeat-detect save, and a project tag fallback reach the agent as notices. Before, they went to stderr or a hidden log level (#2858, #2746, #2833) [fix:hook]
- The commit gate denies a commit when the task nudge lock is busy, and the post-tool nudge skips its save, so one write cannot overwrite the other's marker (#2747) [fix:hook]
- A transcript whose link cannot be recorded no longer leads to a second transcript on the next event, and a corrupt session map that is moved aside is now a notice (#2834) [fix:hook]
- Two processes that rotate the session log at once no longer lose a generation (#2831) [fix:hook]
- The `pr` status-line widget shows `pr: gh missing`, `pr: gh not logged in`, or `pr: gh failed` instead of hiding the PR for a minute. See [configuration](https://phaedrus1992.github.io/llmenv/docs/configuration) (#2821) [fix:cli]
- A PATH check that cannot run `which` is an error, not "not installed". `export` and `regenerate` fail with the cause, `setup` stops, and `doctor` prints the cause (#2753) [fix:adapter]
- Recalled memory that an engine takes no context for, such as Crush on SessionStart, is logged with its size (#2770) [fix:hook]
- `llmenv doctor --gc` removes old codebase-memory index files from `state/codebase-memory`, which no server reads since v3.11.1. See [commands](https://phaedrus1992.github.io/llmenv/docs/commands) (#2817) [fix:materialize]
- An ICM outage in the adaptive recall flows reaches the agent as a notice. Before, it went to stderr, which the engine drops (#2868) [fix:hook]
- The transcript migration logs each folder it skips, and keeps a non-UTF-8 folder name. Before, an unreadable entry was skipped with no word (#2868) [fix:materialize]
- `llmenv doctor` stops a tool's `--version` call after 10 seconds and logs why a version is unknown, and `llmenv setup` reports a `settings.json` or `plugins.json` that it cannot check (#2868) [fix:cli]
- `llmenv upgrade` replaces the binary that a symlink points to, not the symlink. Before, the rename replaced the link and the real binary kept the old version (#2580) [fix:upgrade]
- An MCP server header whose name appears twice with different case now fails with an error that names it. Before, one of the two values was dropped without a word (#2881) [fix:mcp]
- A dotfiles symlink at `settings.json`, `.claude.json`, `plugins/installed_plugins.json`, or `config.yaml` stays a symlink when llmenv writes the file. llmenv writes the link target and leaves its folder's permissions alone. Before, the write replaced the link with a plain file and left the linked file stale. See [troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#a-config-file-is-a-symlink-to-a-dotfiles-repo) (#2883) [fix:adapter]
- `llmenv upgrade` stops a new binary that does not answer `--version` in time, then restores the backup with a message. Before, the upgrade blocked with no output (#2885) [fix:upgrade]
- Network and SSID scope detection stop a `route`, `arp`, `networksetup`, or `ipconfig` call that does not answer in time, and count it as no reading. Before, a stuck call blocked the shell prompt and `llmenv doctor` (#2885) [fix:scope]
- A skill or bundle script that llmenv renders keeps its executable bit, so a skill that runs its script directly no longer fails with permission denied (#2967) [fix:materialize]

### Security

- Update `rustls` to 0.23.46, which fixes RUSTSEC-2026-0346, RUSTSEC-2026-0347, RUSTSEC-2026-0348, and RUSTSEC-2026-0349. They cover TLS secrets in `Debug` output, application data sent after an ECH rejection, unbounded Brotli certificate decompression, and a key-exchange downgrade [fix:deps]
- **BREAKING:** The MCP HTTP client ignores the proxy variables (`HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`), so a request to a private address cannot leave through a proxy. An MCP server that is reachable only through a proxy no longer works. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp) (#2484) [fix:hook]
- llmenv stops reading an MCP reply larger than 8 MiB and reports it as an error, so a faulty server cannot use up the memory of a hook. An error reply is cut at 4 KiB in the message (#2960) [fix:mcp]

## [3.12.2] - 2026-10-10

3.12.2 is a bug-fix release for 3.12.1.
It makes the task commit gate harder to slip past, limits where llmenv connects and writes, and replaces a set of silent failures with errors that name the problem.

**Security.**
The umans usage fetch connects only to the addresses that passed the private-network check (#2518).
`llmenv upgrade` downloads only from GitHub hosts over HTTPS, and `LLMENV_UPGRADE_GITHUB_API` must be a bare HTTPS base URL (#2525, #2566).
The MCP proxy log refuses a symlink, a hard link, or a FIFO with no reader (#2588).

**Hooks and the commit gate.**
The task commit gate sees a commit inside `bash -lc`, a substitution, or a process substitution, and it denies a command nested more than 32 levels deep (#2537, #2543, #2544, #2620).
The slippage check and the cd advisory read a command the same way, so a write or a `cd` inside a substitution, a subshell, or a brace group counts (#2558, #2619).
The task tracker names the next open task, and a shell command no longer counts as a project change (#2530, #2531, #2533).

**Task tracker.**
`llmenv task` refuses to act on another session's task unless you pass `--other-session` (#2584, #2591).
It stops with an error that names the file when it cannot read a task file (#2590, #2597, #2598).
`llmenv task done --force` leaves a note with the prior state of the task (#2585).

**Errors that no longer vanish.**
A non-UTF-8 value in `HOME`, `USER`, `CLAUDE_CONFIG_DIR`, `LLMENV_EXTRA_TAGS`, or `CLAUDE_CODE_SESSION_ID` gives an error that names the variable (#2562, #2559, #2589, #2575).
A command whose stdout or stderr pipe closes early exits with status 141 instead of aborting (#2554, #2561).
The MCP proxy, the throttle state file, and hook output writes report the failures that they used to drop (#2572, #2587, #2574, #2577, #2563).

**Consolidation, plugins, and adapters.**
Consolidation refuses an alias `ANTHROPIC_MODEL` and an answer that was cut off, and `llmenv doctor` warns about the alias (#2564, #2565, #2576).
`llmenv plugin-sync` fetches only what an active plugin-collection selects (#2615).
`effort_level` now reaches Haiku 5.5 (#2548).

### Security

- The umans usage request connects only to the addresses that passed the private-network check. It no longer follows redirects or uses proxy settings, so a DNS rebind, a redirect, or a proxy can no longer send the Bearer token to a private or metadata address (#2518) [fix:throttle]
- `llmenv upgrade` downloads a release asset only over HTTPS from `github.com` or `objects.githubusercontent.com`, and it refuses a redirect to any other host. The consolidation client no longer follows redirects, so its API key is not sent to another host (#2525) [fix:upgrade]
- `LLMENV_UPGRADE_GITHUB_API` must be a bare HTTPS base URL, with no username, password, query, or fragment. Any other value fails `llmenv upgrade` with an error that names the variable, so a plain-HTTP or foreign-scheme override cannot choose the installed release (#2566) [fix:cli]
- The MCP proxy log refuses a symlink, a hard-linked file, or a FIFO with no reader at its path, and it checks the type of the file it opened. A file swapped in after the name check no longer receives the proxy's stderr (#2588) [fix:mcp]

### Fixed

- A throttle usage fetch that starts inside an async runtime no longer panics. The fetch runs on its own thread (#2527) [fix:throttle]
- The task tracker names the next open task when tasks are queued and none is in progress. The first file edit gets that reminder, and a denied `git commit` names the task too. The work nudge counts file edits and writes only, so a shell command no longer counts as a project change (#2530, #2531, #2533) [fix:task]
- A `llmenv task done` or `llmenv task wait` earlier in the same command no longer lets an untracked commit pass the commit gate (#2532) [fix:task]
- The task commit gate denies a commit run as `bash -lc "git commit ..."`, `$(git commit ...)`, a backtick substitution, or a process substitution `<(git commit ...)` or `>(git commit ...)`. It runs a substitution in shell order, so in `git commit -m "$(llmenv task done x)"` the task ends first, as bash runs it, and the gate denies the commit. A command that nests substitutions more than 32 levels deep is denied on every attempt, with a message that names the limit and says to split the command (#2537, #2543, #2544, #2620) [fix:hook]
- `effort_level` now reaches Haiku 5.5. It was written only to Opus 5.5 before, so the `haiku` alias ignored it (#2548) [fix:adapter]
- Consolidation and upgrade errors name the variable or URL and the next step. A non-UTF-8 `ANTHROPIC_MODEL` or `LLMENV_UPGRADE_GITHUB_API` fails the run instead of falling back to the default. An `llmenv upgrade` error names the request URL, a non-JSON response shows the start of its body, and the error says so when `LLMENV_UPGRADE_GITHUB_API` is set (#2546, #2578) [fix:cli]
- A Bash `cat`, `head`, `tail`, `sed -n`, or `grep` of one file counts as a read for the read-before-Write guard, so a later Write is no longer denied as unread (#2549) [fix:hook]
- A command whose stdout or stderr pipe closes early, such as `llmenv task ls | head`, exits with status 141 and no crash report. It used to abort (#2554, #2561) [fix:cli]
- A hook output write that fails for a reason other than a closed pipe is logged. It used to be dropped without a message (#2563) [fix:hook]
- Consolidation fails when `ANTHROPIC_MODEL` is a Claude Code alias such as `opus`, or is empty. It used to run on `claude-sonnet-5` instead of the model you set. `llmenv doctor` shows the same problem as a warning when an enabled memory entry uses the `anthropic-api` backend (#2564, #2576) [fix:cli]
- Consolidation refuses an answer that did not end normally, such as one cut off at the 4096-token limit. It used to store the cut last rule as complete (#2565) [fix:cli]
- The MCP proxy fails to start when it cannot record its lock pid, rotate its log, or set the log mode to `0600`. It used to drop each of these errors without a message. Its spawn lock is never empty, so a second `llmenv export` cannot reclaim a live proxy's lock while the holder writes its pid (#2572, #2587) [fix:mcp]
- `llmenv task start`, `done`, `wait`, `note`, `block`, `edit`, `reopen`, and `clear` refuse a task that belongs to another session. The refusal names the owning session. Pass `--other-session <owner-id>` with that session's id to act on it anyway. A bare `--force` no longer closes another session's task (#2584, #2591) [fix:task]
- A non-UTF-8 `HOME`, `USER`, `CLAUDE_CONFIG_DIR`, `LLMENV_EXTRA_TAGS`, or `CLAUDE_CODE_SESSION_ID` is no longer treated as unset. A command that reads one stops with an error that names the variable. This covers `llmenv doctor`, `llmenv setup`, user-scope matching, the keychain read, and the task project tag. The config guard prints its error and does not run. A hook logs the error and skips the bundle features. A bad session id logs a warning, and session ownership falls back as if no session existed (#2562, #2559, #2589, #2575) [fix:task]
- `llmenv setup` warns when `USER` is unset. The generated setup then names the user `unknown` (#2560) [fix:cli]
- `llmenv task` stops with an error that names the file when it cannot read or parse a task file. `edit` refuses a parent change over a corrupt ancestor, and `start` refuses a child under a corrupt parent (a deleted parent still lets the child start). `start` and `clear --session` stop instead of skipping the file, so a session no longer looks empty or finished. Finish and abandon use the same strict read (#2590, #2597, #2598) [fix:task]
- A throttle hook failure is written to the session log as well as stderr. A throttle state file that cannot be read or removed reports its path. A stale `throttle.json` that cannot be removed fails the export instead of leaving throttling on, and an unreadable file no longer turns throttling off without a message (#2574, #2577) [fix:throttle]
- The slippage check sees a modifying command inside a substitution, a subshell, a brace group, or after a single `&`. It used to miss these (#2558) [fix:hook]
- `llmenv plugin-sync` fetches and checks only the marketplaces and plugins that an active plugin-collection selects. A profile that is not active no longer fails the sync with a plugin-not-found error (#2615) [fix:plugins]
- `llmenv task done --force` on an `open`, `wip`, or `waiting` task adds a note that names the prior state, the time, and the caller. A repeat `done` no longer rewrites `updated_at` (#2585) [fix:task]
- The working-directory advisory sees a `cd` inside `$( )`, a subshell `( )`, or a brace group `{ }`. It used to miss those (#2619) [fix:hook]
- A failed statusline read, cache `chmod`, or cache cleanup is logged with its path. A failed removal of a broken plugin clone no longer reports that the clone was removed (#2573) [fix:cli]

## [3.12.1] - 2026-10-07

3.12.1 fixes six bugs in the 3.12.0 release.

**Hooks and task tracker.**
The Stop hook no longer repeats the same task reminder every turn (#2511).
Features that only a bundle sets now work in the hooks (#2460).
A bare task slug resolves in the caller's open session first (#2501).

**Memory and MCP.**
Memory prune rejects a record with a `nan` or `inf` weight.
The SessionStart memory health check works with a `.local` memory host that has link-local addresses (#2512).

**Plugins.**
`llmenv plugin-sync` skips a path marketplace that is missing on this host and syncs the rest (#2513).

### Fixed

- A feature that only a bundle's `bundle.yaml` sets now works in the hooks. The hooks and `llmenv config-context` read the root `features:` block only, so `task_tracker`, `read_once`, `repeat_detect`, `slippage`, and `cd_guard` registered their hooks and then ran them switched off. They now resolve each one the way the adapter does (#2460) [fix:hook]
- A bare task slug now resolves in the caller's open session first. Before, a done task from a finished session kept its slug, and `llmenv task start` or `done` on that slug hit the old task with no warning. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#2501) [fix:task]
- Memory prune no longer treats a record with a `nan` or `inf` weight as a valid record. [fix:memory]
- The Stop hook no longer repeats the same task reminder every turn until Claude Code ends the loop. A Stop that a Stop hook caused gets no reminder, an unchanged reminder is shown once, and the reminder names only the sessions of the conversation that stops. See [Stop reminder rules](https://phaedrus1992.github.io/llmenv/docs/commands#stop-reminder-rules). (#2511) [fix:hook]
- The SessionStart memory health check no longer reports memory as dead when the memory host is a `.local` name that also resolves to link-local IPv6 addresses. llmenv drops the link-local addresses and connects to the rest. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp). (#2512) [fix:mcp]
- `llmenv plugin-sync` no longer stops at a path marketplace whose directory is missing on this host. It warns, skips that marketplace, and syncs the rest. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#plugin-sync). (#2513) [fix:plugins]

## [3.12.0] - 2026-10-06

3.12.0 makes the agent's working state durable and the background plumbing honest.
The task tracker, ICM memory, and MCP servers now report failures, survive a dead child process, and stop trusting input they cannot check.
It also adds a few Claude Code settings and `doctor` checks for the 2.1.28x line.

**Task tracker.**
Tasks gain sub-tasks and a queue: top-level tasks run in order, sub-tasks run in parallel, and a parent closes only after its children (#2455).
`task reopen` undoes a `done` by mistake (#2471), and `task done` and `session finish` refuse to close work that never started or is still open (#2416).
Sessions record resume context (notes, issue, branch, plan docs), so a fresh agent can pick up cold (#2339).
SessionStart now injects a fixed statement of the tracking rules, and nudges fire while work happens, including a deny on the first commit with no task (#2456, #2457).

**Memory (ICM).**
Recall is adaptive: each memory goes out once per context, and prompts, failed tool calls, and subagents pull what matches them (#2249).
The session wake-up pack now reaches the model, and recall calls name the session's project, so a remote ICM server no longer answers from an unrelated project (#2251, #2253, #2313).
Post-session consolidation runs on `SessionEnd`, reads only the current project, and skips rules it already stored (#2355, #2387).
Background work writes a checkpoint and resumes at the next session start, and a request id keeps a retried store from writing twice (#2396, #2397).
`memory prune` is safer: it refuses when it cannot apply `retention`, reads one project only, and ignores forged record headers (#2386).

**MCP and codebase-memory.**
Session start probes the memory server and `codebase-memory-mcp` with a real `initialize`, restarts a stopped ICM proxy, and names any server that stays down (#2358).
`features.codebase_memory[]` adds `allowed_roots` and `mem_budget_mb`, and `index_repository` calls outside the allowed roots are denied (#2406, #2154).
The MCP client now fails on an `isError` reply, follows no redirect, and refuses plain `http://` to a public address, at run time and at config render (#2476, #2483).

**Claude Code adapter and config.**
`capabilities.model_effort` sets effort per model, and `effort_level` now reaches Opus 5.5 (#2144).
`capabilities.advisor_size` becomes `advisor_model` (#2409), and `always_load` keeps chosen MCP tools out of tool-search deferral (#2356).
claude.ai account skill and plugin sync is off by default, so llmenv's scope rules apply (#2146).
Each session writes an agent-config document that a `PostModelSwitch` hook keeps current (#2398).
A corrupt `settings.json` is kept as `settings.json.corrupt`, and a stale rendered MCP key no longer survives a re-render (#2376).

**Plugins and scopes.**
Marketplace plugins can use `git-subdir` sources and `sha` pins, and the `github` source form with no `url` now syncs (#2441, #2440).
Network scopes match on `match.cidr` and `match.ssid`, which were accepted before but ignored, and macOS `arp` MAC addresses now match (#1051, #2487).

**`llmenv doctor`.**
New checks cover retired Claude Code settings, the ICM server version, the size of always-loaded instructions, MCP text that Claude Code cuts at 2,048 characters, the codebase-memory index result, and unfinished background work.
`doctor --restart-memory-proxy` replaces the `pkill` advice, which stopped every session's proxy (#2417).

**Breaking changes.**
`advisor_size` is removed, `effort_level` rejects values Claude Code does not accept, and `task add --no-parent` does nothing now.
`task done` and `task session finish` refuse without `--force` or `--abandon-open`, and `git://` and `<helper>::` plugin sources are rejected.
Each one carries a `**BREAKING:**` prefix below.

### Added

- ICM recall now adapts to the session instead of sending the same memory block on every prompt. Each memory goes out once per context (again after a compaction or `/clear`), and each prompt pulls memories that match what you're asking and what the session just touched, plus related topics; a failed tool call gets memories about that error, and a new subagent gets memories for its task. On by default; set `features.memory[].adaptive_recall: false` to get the old behavior. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresmemory) (#2249) [feat:hook-run]
- `capabilities.model_effort` sets the start effort and an effort cap per Claude model, rendered into Claude Code's `modelSettings`. Levels you save with `/effort` for other models survive `llmenv regenerate`. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#effort_level-and-model_effort-claude-code) (#2144) [feat:config]
- `llmenv doctor` warns about retired Claude Code settings, environment variables, permission tools, and MCP server types in the rendered config, and names what to use instead. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#doctor-warns-about-retired-claude-code-settings) (#2145) [feat:doctor]
- `llmenv doctor` reports the ICM server version on the host that serves memory, and warns below 0.10.60 (adaptive recall returns little) and 0.10.64 (weaker ranking). See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#memory-backend-issues) (#2261) [feat:doctor]
- `llmenv task start --reopen` moves a `done` task back to `open` and starts it, for a step closed before its work was finished. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#2338) [feat:task]
- Session start checks that the memory server and `codebase-memory-mcp` answer an MCP `initialize`, restarts a stopped ICM proxy on the host that serves memory, and names any server that stays down, with the fix. `llmenv doctor` runs the same check under `MCP servers:`. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp#session-start-health-check-added-in-v3120) (#2358) [feat:hook]
- `llmenv task session start` records resume context: notes, issues, branch, base, memory topics, and plan docs, with `session edit` and `session note` to change it. The SessionStart reminder, `session show`, and `session summary` print it, and llmenv fills the branch and issue from git. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands#resume-context-added-in-v3120) (#2339) [feat:task]
- `llmenv task add --detail` and `task edit --detail` store what someone needs to do a task cold. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#2339) [feat:task]
- `mcp[].always_load` and `features.memory[].always_load` render Claude Code's per-server `alwaysLoad`, which keeps a server's tools out of tool-search deferral. Unset renders nothing. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#mcp) (#2356) [feat:adapter]
- Claude Code sessions write an agent-config document (engine, model, effort, project, tags, config hash) to the state dir, and a `PostModelSwitch` hook keeps the model current. A resumed or compacted session starts with a one-line `[llmenv session]` summary of it, and `llmenv task session summary` shows a `running as` line. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#agent-config) (#2398) [feat:hook]
- `llmenv doctor` reports the size of the always-loaded instruction text (`CLAUDE.md` and rules without a `paths:` filter), names the largest bundles, and warns over Claude Code's large-file limit. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#doctor) (#2357) [feat:doctor]
- `llmenv doctor` measures the instructions and tool descriptions of each MCP server and warns when Claude Code would cut them at its 2,048-character limit. `llmenv doctor --probe-mcp` also measures stdio servers. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#doctor) (#2148) [feat:doctor]
- Marketplace plugin entries with a `git-subdir` source install the plugin from the named folder of the repo, and a `sha` pins the exact commit for `github`, `url`, and `git-subdir` sources. `archive` and `command` sources are skipped with a warning that names the kind. See [Plugins](https://phaedrus1992.github.io/llmenv/docs/plugins#plugin-sources-in-a-marketplace-manifest) (#2441) [feat:plugins]
- `features.codebase_memory[].mem_budget_mb` sets `CBM_MEM_BUDGET_MB` for the server and the SessionStart index. `llmenv doctor` reports the result of the last codebase-memory index, including the budget to set after an over-budget stop. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp#codebase-memory-codebase_memory) (#2154) [feat:mcp]
- `features.codebase_memory[].allowed_roots` adds folders that codebase-memory-mcp may index. llmenv records the project root, its own folders, the code-explorer cache, and these entries at SessionStart, warns about a root the server refuses, and denies an `index_repository` call outside them. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp#codebase-memory-codebase_memory) (#2406) [feat:mcp]
- `llmenv doctor --restart-memory-proxy` stops the local memory proxy that the pidfile names and starts it again. Each proxy start writes a line to `mcp-proxy.log` with the spawner (`export`, `session-start`, or `restart`). See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#memory-backend-issues) (#2417) [fix:mcp]
- `llmenv task add --child-of` makes a sub-task: sub-tasks run in parallel and the parent cannot be marked done before they are. `--parallel` takes a task out of the queue, `--after` records a task that must finish first, and `task session start --task` adds the first tasks with the session. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#2455) [feat:task]
- The task tracker nudges while work happens: a reminder after a workflow skill starts, a nudge after several tool calls with no task, a reminder to park a task when the agent asks the user a question, and a one-time deny of the first `git commit` or `gh pr create` with no task in progress. An open session with no tasks is now reported. Switches: `features.task_tracker.nudges` and `enforce_commit`. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task-nudges-added-in-v3120) (#2456) [feat:task]
- While the task tracker is on, SessionStart injects a fixed statement of the tracking rules with the exact `llmenv task` commands, so an empty personal config gets them. `llmenv doctor` warns about instruction text that says the task tools are blocked or forbids `llmenv task`. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#core-task-rules-added-in-v3120) (#2457) [feat:task]
- `llmenv task reopen <slug>...` moves one or more `done` tasks back to `open`, keeping their notes and parent, and refuses the whole call if any task is not `done`. This is the undo for a task closed by mistake. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#2471) [feat:task]

### Changed

- The Claude Code adapter now disables claude.ai account skill and plugin sync by default (`syncClaudeAiSkills`/`syncClaudeAiPlugins: false`). Since Claude Code 2.1.275, a signed-in session downloads the skills and plugins enabled on that account and loads them into every scope, going around llmenv's own scope rules. Set `native.claude_code.syncClaudeAiSkills: true` (and the plugins equivalent) to opt back in; on the first render after upgrade, Claude Code moves already-synced items into `skills/.trash/`/`plugins/.trash/` rather than deleting them. See [What the Claude Code adapter emits](https://phaedrus1992.github.io/llmenv/docs/engines#what-the-claude-code-adapter-emits) (#2146) [feat:adapter]
- With `adaptive_recall: false`, the per-prompt natural-language recall now names the session's project. It used to be filtered by whatever directory the `icm serve` process happened to run in, which on a remote ICM server meant memories from an unrelated project (#2253) [fix:hooks]
- The session-start memory block in Claude Code and opencode now starts with `[ICM MEMORY CONTEXT (session start)]`, so the model can tell it apart from per-prompt recall. A resumed or forked session no longer fetches and injects a second wake-up pack, since its conversation already holds the first one. opencode also receives the block now, in its first message; llmenv used to drop it. See [`hook-run`](https://phaedrus1992.github.io/llmenv/docs/commands#hook-run) (#2142) [fix:adapter]
- **BREAKING:** `effort_level` (in `capabilities` and `features.slippage`) now fails validation unless it is `low`, `medium`, `high`, or `xhigh`, the values Claude Code accepts in settings. It used to take any string. For `max` or `ultracode`, the error names the setting to use instead. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#effort_level-and-model_effort-claude-code) (#2144) [feat:config]
- `llmenv doctor` no longer recommends `BASH_MAX_OUTPUT_LENGTH` when `bashOutputMaxChars` is set, since Claude Code ignores the variable then, and no longer warns about an unset prompt-cache TTL, since subscription plans get 1 hour automatically. `CLAUDE_CODE_PROMPT_CACHE_TTL=1h` now passes the check. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#doctor-warns-about-retired-claude-code-settings) (#2145) [feat:doctor]
- The opencode adapter now warns for each agent frontmatter field it drops, such as Claude Code's `omitClaudeMd`, the same way it already does for command frontmatter. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#skipping-claudemd-in-a-subagent-claude-code) (#2150) [feat:adapter]
- The consolidation `claude -p` call no longer waits for MCP servers to connect (`CLAUDE_CODE_MCP_STARTUP_WAIT_MS=0`), so it starts faster (#2148) [perf:consolidation]
- `llmenv task show --current` prints each session's resume context on stderr. Its JSON on stdout does not change (#2339) [feat:task]
- `capabilities.advisor_size` is now `capabilities.advisor_model` and renders Claude Code's `advisorModel`. Use `fable`, `opus`, `sonnet`, or a model ID. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#advisor_model-claude-code) (#2409) [fix:config]
- **BREAKING:** `llmenv task done` refuses a task that was never started, and `llmenv task session finish` refuses while a task is `open`, `wip`, or `waiting`. Both exit non-zero with the fix. `task done --force` and `task session finish --abandon-open` override them, and the native-tool redirect never forces. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#2416) [fix:task]
- The ICM tools now load with the prompt in Claude Code, so the model no longer calls tool search before a recall or a store. Set `features.memory[].always_load: false` to defer them again (#2356) [feat:adapter]
- **BREAKING:** Plugin and marketplace sources that use `git://` or a `<helper>::` remote helper are rejected, like `ext::` and `http://` before. A pin (`sha` or `ref`) that is not a string is an error, not an unpinned clone (#2441) [fix:plugins]
- The session-start notice for a memory proxy that does not answer names `llmenv doctor --restart-memory-proxy` instead of `pkill`, which stopped the proxy of every session (#2417) [fix:mcp]
- **BREAKING:** A new task no longer chains onto the previous one. Top-level tasks form a queue: `llmenv task start` refuses a task while the task ahead of it is not done or waiting, and `--force` overrides. The warning for an undone parent is gone, and `task add --no-parent` now does nothing. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#2455) [feat:task]
- A session started in `$HOME`, in a parent of `$HOME`, or in `/` is no longer recorded as an allowed codebase-memory root, because the server keeps a root for good. `llmenv doctor` and the SessionStart notice say so. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featurescodebase_memory) [fix:mcp]
- `llmenv memory prune` reads only the memories of the current project and refuses to run when it cannot tell the project, where it used to read whatever ICM's own working folder held. The `memory prune`, `hook-run`, and `check-stale` help text now matches what the commands do. See [`memory`](https://phaedrus1992.github.io/llmenv/docs/commands#memory) [fix:cli]
- The first Stop-hook idle reminder now offers `llmenv task wait <slug> "<reason>"` next to `llmenv task start <slug>`, so an agent whose next step needs the user is not told to start work that cannot start. See [Task nudges](https://phaedrus1992.github.io/llmenv/docs/commands#task-nudges-added-in-v3120) (#2468) [feat:task]

### Removed

- **BREAKING:** `capabilities.advisor_size`. It rendered an `advisorSize` key that Claude Code never read. A config that still sets it fails validation and names `advisor_model`, and `llmenv doctor` warns about a stale `advisorSize` in a rendered `settings.json` (#2409) [fix:config]

### Fixed

- The session-start wake-up pack now reaches the model in Claude Code. llmenv fetched it from ICM at every session start and then threw it away, because the output for `SessionStart` was suppressed along with `SessionEnd`. The wake-up call now also names the session's project, so a remote ICM server returns this project's context instead of whichever project its own working directory points at (#2251) [fix:adapter]
- Failures of the hooks that run in the background (state folder, recall ledger, agent-config document, spawn and pipe errors) log at error level, so they show at the default log level. [fix:hook-run]
- `llmenv task start` no longer refuses a task that's blocked on the task added right before it once that blocker is done. `task add` parents each new task under the previous one, so the block check was waiting on the blocked task itself and could never pass without `--force` (#2300) [fix:task]
- On the ICM server host, `icm serve` now always serves the store your ICM config names. Since ICM 0.10.64 it picks `<git root>/.icm/memories.db` from its working directory, so a proxy that first started inside such a repo served that one project's database to every session on the host. llmenv now starts it in the filesystem root, which has no git root. See [Memory backend](https://phaedrus1992.github.io/llmenv/docs/mcp) (#2262) [fix:mcp]
- An agent's own `icm_memory_recall` or `icm_wake_up` call with no `project` argument now searches every project instead of just preference memories. ICM names its default project filter after the `icm serve` working directory, which was llmenv's `icm-serve` state dir, a project nothing is stored under. `icm serve` now runs in `/` with inherited `GIT_DIR`/`GIT_WORK_TREE` removed, and llmenv refuses to start it with a relative `ICM_DB`. See [Memory backend](https://phaedrus1992.github.io/llmenv/docs/mcp) (#2313) [fix:mcp]
- A `config.yaml` whose `capabilities` block set only `output_styles` no longer loses them. The merge skipped that block as empty because the emptiness check left out `output_styles` [fix:config]
- `capabilities.effort_level` now reaches Opus 5.5 in Claude Code. Opus 5.5 ignores the top-level `effortLevel` in the user settings file, which is the file llmenv renders, so the setting (and slippage control's `effort_level`) did nothing on the default model. llmenv now also writes it to `modelSettings`. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#effort_level-and-model_effort-claude-code) (#2144) [fix:adapter]
- `llmenv doctor` shows the `Lifecycle hooks (claude_code):` section again. Since v3.11.0 it compared the adapter's display name `claude-code` to `claude_code`, so the section never printed. [fix:doctor]
- The task-tracker Stop hook now speaks up when a session has open tasks and nothing in progress. It used to list `wip` tasks only, so an agent that added its steps and never started any got no reminder at all. `llmenv task done` also notes when a task goes straight from `open` to `done`. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#2338) [fix:task]
- `llmenv task add` works again after `llmenv task session start --new`. With two sessions open it refused to guess, even for the session you just started. A session now remembers the Claude Code conversation that started or resumed it, and `task add` and `task session finish|show|summary` pick that one. The `session start` checkpoint also says when an open session is yours from before a `/clear`. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands#task-sessions-905) (#2365) [fix:task]
- `llmenv export` now starts the local `mcp-proxy` when a bundle declares this host as the memory server. It only looked at `config.yaml`, so hooks pointed at a proxy nothing had started. See [Memory backend](https://phaedrus1992.github.io/llmenv/docs/mcp) (#2344) [fix:export]
- Post-session consolidation actually runs now, on Claude Code's `SessionEnd`. It waited for an event no adapter sends, so `consolidation.enabled: true` did nothing. The `claude -p` it runs no longer loads llmenv's hooks and MCP servers, and can't kick off consolidation again from its own session end. A bundle-declared memory entry's consolidation settings count too. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#post-session-consolidation) (#2355) [fix:consolidation]
- A bundle-declared memory entry's `default_type` and `default_importance` now tag stored memories. Only `config.yaml` entries applied them before. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresmemory) (#2370) [fix:memory]
- A removed `env` pin no longer survives in `.claude.json`. When llmenv stopped writing `CBM_ALLOWED_ROOT` for codebase-memory-mcp, the old value stayed in the server entry on every re-render, so the server kept refusing paths outside the project. A server entry llmenv owns now drops `command`, `args`, `env`, `url`, `headers`, and `timeout` that the new render does not write. Keys Claude Code adds itself still survive. (#2376) [fix:adapter]
- `llmenv memory prune` and `auto_prune` no longer delete fresh medium-importance memories when `memory.retention` is set. ICM's recall output has no record age or type, so the durations cannot apply; prune now refuses with an error and forgets nothing. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#memory) (#2386) [fix:memory]
- Post-session consolidation reads only the current project's memories, and skips a rule that matches one already stored. Before, it saw every project and stored near-identical high-importance rules again each session. Rules now go to the topic `llmenv-consolidation-<project>`, so they surface for their own project; rules stored earlier stay under `llmenv-consolidation`. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresmemory) (#2387) [fix:consolidation]
- Claude Code's read-once, read-before-edit, and repeat-call hooks forget what a session has seen after `/clear` or a compaction. Before, read-once in `deny` mode blocked the re-read that `CLAUDE.md` asks for, and read-before-edit let an edit through on the strength of a read the model no longer had. (#2381) [fix:hook]
- `llmenv doctor` no longer recommends `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` when `autoCompactEnabled` is `false`, and it names the `autoCompactWindow` that the percentage applies to (#2345) [fix:doctor]
- `llmenv doctor` warns when `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` is above 100, and reports a state folder that it cannot resolve. [fix:doctor]
- The Stop reminder for a session with open tasks no longer offers `llmenv task session finish`, which now refuses until the tasks are finished (#2416) [fix:task]
- `llmenv task session finish` and the session resume commands no longer report a corrupt or unreadable session file as "no session found". They name the file and the cause (#2424) [fix:task]
- Background work is no longer lost when a child dies or ICM is down. Consolidation, the memory store of a web fetch, the transcript records, and the codebase-memory index write a checkpoint, and the next session start runs unfinished jobs again. `llmenv doctor` lists what is left. A request id keeps a resumed or retried store from writing the same memory twice. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#background-work-that-did-not-finish) (#2396, #2397) [feat:hook]
- A detached background job keeps its input when the parent fails to pipe all of it: the job reads the checkpoint instead of losing the event. A checkpoint folder or file that cannot be read shows in `llmenv doctor`. [fix:hook]
- A marketplace plugin whose `source` is `{"source": "github", "repo": "owner/name"}` with no `url` now syncs, and its `ref` selects the branch or tag. Before, llmenv skipped it as "not found in marketplace manifest". See [Plugins](https://phaedrus1992.github.io/llmenv/docs/plugins#plugin-sources-in-a-marketplace-manifest) (#2440) [fix:plugins]
- `llmenv plugin-sync` re-clones a pinned plugin payload, so a changed `ref` in the marketplace manifest takes effect. Before, it kept the old checkout and reported success (#2442) [fix:plugins]
- A `ref` on a `url` plugin source is honored. Before, it was ignored (#2441) [fix:plugins]
- A codebase-memory tool error is no longer taken for success. An MCP reply with `isError: true` fails the call, so a failed ICM store is not marked as stored and is retried. [fix:hook-run]
- `llmenv memory prune` checks `retention` on the merged active memory entry, so a bundle-declared entry counts, and a failed auto-prune prints a warning. [fix:memory]
- `features.codebase_memory[].allowed_roots` entries are checked with the same `$NAME` and `${NAME}` rules that expand them, so `$` or `${` alone fails `llmenv validate`. An entry that cannot expand, and an entry that is not a folder, are reported in `llmenv doctor` and the SessionStart notice. The `index_repository` guard denies when it cannot read its inputs, and its deny text says when the recorded roots could not be read. [fix:config]
- A corrupt `settings.json` is moved to `settings.json.corrupt` before llmenv writes a new one, instead of being overwritten. A skipped skill symlink, a plugin without a manifest, an unwritable hooks record, and a bundle hook path that cannot be moved to the cache folder now print a warning at the default log level. [fix:adapter]
- `llmenv memory prune` no longer takes a line inside a memory's text for a record header, so stored text cannot choose which other memory is forgotten. [fix:memory]
- A bundle hook with an inline shell command no longer triggers the "path ... is not in the bundle files" warning because of a `/` in jq `//`, `2>/dev/null`, or a URL. The warning now fires for script paths only, names the bundle and the path, and prints once for each bundle and path. A token such as `2>/dev/null` is also no longer rewritten into a cache path. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#a-bundle-hook-warns-that-a-path-is-not-in-the-bundle-files) (#2466) [fix:adapter]
- Network scopes now match on macOS, where `arp` prints a MAC with the leading zero of an octet dropped (`1c:b:8b:e4:5f:94`). llmenv pads both the detected and the configured `gateway_mac` before it compares them (#2487) [fix:scope]
- Network scopes now match on `match.cidr` (any local interface address inside the IPv4 or IPv6 block) and `match.ssid` (the Wi-Fi name; on Linux it comes from the active `nmcli` connection). Loopback and link-local addresses never match a `cidr`. Before, both fields were accepted and silently ignored, so a scope that used only them never fired. A scope that sets several fields needs all of them to match. `llmenv doctor` warns when the platform hides the SSID, as macOS 15 does. See [Network match fields](https://phaedrus1992.github.io/llmenv/docs/configuration#network-match-fields) (#1051) [feat:scope]
- The session-start MCP health check no longer skips the memory server when another `mcp` entry fails to resolve. It also reports a probe that crashed, a closed pipe, and a health check that cannot run, and it bounds the reason it shows the agent (#2358) [fix:hook]

### Security

- The MCP HTTP client follows no redirect. Before, it did when no header was set, and a redirect could reach an address that the SSRF check had not approved. [fix:hook-run]
- A session id that is not a plain name is rejected by the `llmenv task session` commands, so `../x` cannot reach a file outside the session folder. [fix:task]
- Bidirectional-override and zero-width characters in text from files or the network are escaped before they reach the terminal. [fix:util]
- The MCP HTTP client refuses a plain `http://` URL that resolves to a public address, so a memory payload or a header token never crosses the internet in clear text. Loopback, private, and Tailscale addresses still work over `http://`. See [MCP security](https://phaedrus1992.github.io/llmenv/docs/mcp#security-considerations) (#2476) [fix:mcp]
- `llmenv export`, `regenerate`, and `doctor` now refuse an `http://` MCP URL or memory `host:` address that is a public IP, and say to use `https://`. Before, the agent connected in clear text, with its bearer headers, to an address that llmenv's own client refused. `doctor` also warns when an `http://` hostname resolves to a public address. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp) (#2483) [fix:mcp]
- The MCP client's address check now sees an IPv4 address wrapped in NAT64 (`64:ff9b::/96`), 6to4 (`2002::/16`), or IPv4-compatible IPv6 form, so a link-local or metadata address behind one is blocked. Its URL errors no longer print credentials or a token from the query string (#2476) [fix:mcp]

## [3.11.2] - 2026-09-27

This is a bugfix sprint: llmenv had several places where it trusted stale or wrong state without checking it.

A hardcoded model id for the `anthropic-api` consolidation backend didn't exist, so it failed every call. A shell hook and a session-log event both trusted an environment inherited from a different project instead of checking the current directory. A leading `~` in a config path or in `LLMENV_CONFIG_DIR`/`LLMENV_STATE_DIR` silently resolved to the wrong directory in release builds. None of these failed loudly — they just did the wrong thing.

Alongside those fixes, this release tightens llmenv's integration with codebase-memory-mcp 0.11.0 (tool tiers, a version-floor check in `llmenv doctor`, and a `SessionStart` memory recall that's now capped in size and ordered most-specific-first), trims duplicate bytes out of ICM's scope-context storage, and cleans up a disabled plugin's leftover hooks instead of leaving them firing forever.

### Added

- `llmenv doctor` warns when the installed codebase-memory-mcp is older than 0.11.0, the release llmenv's tool tiers and guidance assume. See [`doctor`](https://phaedrus1992.github.io/llmenv/docs/commands)

### Fixed

- The `anthropic-api` consolidation backend defaulted to a model id that does not exist (`claude-sonnet-5-20250624`), so every call failed unless `ANTHROPIC_MODEL` was set. It now defaults to `claude-sonnet-5`, and an `ANTHROPIC_MODEL` alias such as `opus` (valid for Claude Code, rejected by the Messages API) is ignored with a warning. `llmenv doctor` no longer claims a stale default for `CLAUDE_CODE_SUBAGENT_MODEL`. See [Post-session consolidation](https://phaedrus1992.github.io/llmenv/docs/configuration#post-session-consolidation)
- codebase-memory-mcp 0.11.0's new read-only tools (`get_file_outline`, `compare_graphs`) no longer prompt on every call, and `index_repository` with `persistence: true` is denied, so a model can no longer write a `.codebase-memory/graph.db.zst` artifact into a repo unprompted. See [The `index_repository` name guard](https://phaedrus1992.github.io/llmenv/docs/mcp#the-index_repository-name-guard)
- The `TurnStart` memory recall is now capped at 8,000 bytes of whole records and ordered most specific first (project tags, bundles, broader scopes, then the unfiltered recall). Claude Code was saving the 10-35 KB output to a file and showing the model only a 2 KB preview of the least specific memories. See [Lifecycle hooks](https://phaedrus1992.github.io/llmenv/docs/mcp#lifecycle-hooks)
- `Config::load` now expands a leading `~`/`~user` in the config path itself instead of relying on a `debug_assert` the release build compiled out — a release build previously accepted a tilde-prefixed path silently and failed later with a confusing "failed to read config file" error instead of resolving it. Only `~` itself goes through string handling; the rest of the path joins back on as raw bytes, so a non-UTF-8 path is never mangled either way. `LLMENV_CONFIG_DIR`/`LLMENV_STATE_DIR` had the identical gap — a tilde-prefixed override silently resolved to a literal `./~/...` directory relative to cwd — and are fixed the same way. (#1910)
- The shell hook's (`llmenv hook zsh|bash`) guard against redundant re-renders now compares `$PWD` against the project root it last resolved for, instead of only checking that `$LLMENV_STATE_DIR` is set. A child shell forked into a different project directory — a tmux/zellij pane, or a tool like herdr that forks panes off a parent shell — kept the parent's config, tags, and cache path indefinitely instead of picking up its own project's scope. (#1895)
- The scope-header session-log event now sanitizes the project name the same way tags and bundles already are: control characters are escaped and whitespace runs collapse to `_`. A project name with a control character or embedded space could previously rewrite terminal output or inject a fake `llmenv-tag:`/`llmenv-bundle:` token into content ICM's FTS index searches. llmenv's own internal `tracing` log messages get the same control-character escaping now, for the same reason. See [Finding a session later](https://phaedrus1992.github.io/llmenv/docs/configuration#finding-a-session-later) (#1911)
- Scope-context memory now stores only the tags/bundles/project fields ICM needs, instead of the same record's byte-identical instruction paragraph every project's SessionEnd store repeated. The instruction text is still injected once via SessionStart, so agents see it the same as before — recalling scope context across several projects no longer pays for that paragraph once per project, on every turn. (#1792)
- Disabling or removing a plugin now purges a self-registered hook it wrote into `settings.json`, instead of leaving it behind forever (still firing on every `SessionStart`). Only covers a hook traceable back to that plugin's own resolved install directory — a hook a plugin registers somewhere else entirely is a known, tracked gap (#1932). See [Materialize](https://phaedrus1992.github.io/llmenv/docs/concepts#materialize). (#1793)

## [3.11.1] - 2026-08-25

One change since 3.11.0, and it's a security-posture one: llmenv stops pinning two of codebase-memory-mcp's launch defaults, `CBM_CACHE_DIR` and `CBM_ALLOWED_ROOT`, leaving scope control to the tool's own defaults and whoever configures it.

### Security

- llmenv no longer overrides two of `codebase-memory-mcp`'s defaults when launching it: `CBM_CACHE_DIR` is only set when `codebase_memory[].index_path` is explicitly configured (previously defaulted to `<state_dir>/codebase-memory`, redundant since codebase-memory-mcp's own default cache is already shared per account), and `CBM_ALLOWED_ROOT` is no longer set at all. `CBM_ALLOWED_ROOT` previously pinned the tool to the project root so `index_repository` couldn't be steered outside it (#365) — that restriction is removed by explicit user direction; restricting the tool's scope is now the end user's call via codebase-memory-mcp's own config, not llmenv's default. This is a real security-posture change, not just cleanup: without configuring a restriction yourself, `codebase-memory-mcp` will act on whatever path it's asked to. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featurescodebase_memory) (#1493, #1495)

## [3.11.0] - 2026-08-17

The through-line for this release is configuration llmenv accepted but never acted on. Four `features.slippage` layers — three of them defaulting to `true` — were wired into the config schema and nothing else, so turning them on changed nothing; all four run now, along with two opt-in transcript-scan layers (#317). Most of the opencode adapter work is the same shape: a permission rule could name a key opencode has no equivalent for, overlap another pattern in a way that quietly reversed it, or carry stray whitespace that stopped it matching any tool — each rendered a rule that did nothing, and each is now either a hard render failure or a visible warning (#1328, #1344, #1345). Tags, bundles, and marketplace entries dropped for being malformed used to report at a log level the default filter discards, so a bundle that never fired left no trace anywhere; they say so out loud now (#1345). And `llmenv prune`/`llmenv regenerate` exit non-zero when they fail, instead of exiting 0 over a printed warning (#1346).

`llmenv doctor` gained two reports: the installed versions of the external tools llmenv wires in but doesn't ship, and which Claude Code lifecycle hooks are actually wired in the active scope (#1185, #741). opencode's built-in todo list now feeds the `llmenv task` tracker, the way Claude Code's task tools have since 3.6.0 (#1304).

Security work concentrates on races and silent denies: directory tree walks descend by file descriptor instead of re-resolving a path the caller already checked (#1066), an `index_repository` call that overrides the project key is denied so one call can't replace an unrelated repository's index (#1331), and a blocked tool call finally tells Claude why — the deny used a field name Claude Code doesn't read, so every llmenv deny had been reaching the model with no reason attached. Separately, the `llmenv` crate's library surface is much narrower: ~300 items that were `pub` only because nothing had checked are crate-private now (#1314).

### Added

- `features.slippage`'s remaining layers now do something. `rule_reinjection`, `read_before_edit`, `self_critique`, and `metrics` were accepted by config — three of them defaulting to `true` — but had no implementation, so enabling them changed nothing. All four are wired now, along with the two opt-in transcript-scan layers (`explain_before_act`, `answer_before_act`). See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresslippage) (#317)

- opencode's built-in todo list now feeds the `llmenv task` tracker, the way Claude Code's task tools have since 3.6.0. opencode's `todowrite` replaces the whole list on every call, so llmenv reconciles it against the tracker by task title: new titles are added, `in_progress` starts a task, `completed` finishes it, and a task that disappears from the list is left open rather than guessed at. Gated on the same `block_engine_task_tools` opt-out. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#1304)

- `llmenv doctor` now reports the installed version of the external tools llmenv wires in but doesn't ship (`icm`, `codebase-memory-mcp`) and how to update each. The two differ in what's possible: `icm upgrade --apply` installs its own update, while `codebase-memory-mcp update` only prints the install command for your machine — so llmenv reports that one rather than claiming it updates anything. No network check is made, so the report says what you have, not whether it's current. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#doctor) (#1185)
- `llmenv doctor` now lists which lifecycle hooks (`session_start`, `session_end`, `turn_start`, `stop`) are wired for Claude Code in the active scope, and what would enable any that aren't. There was previously no way to confirm hook wiring from inside llmenv short of reading the generated `settings.json` by hand. `turn_start`'s gate is read straight from the generator; the rest are held in step by a test that renders `settings.json` for each combination and fails if the report disagrees. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#doctor) (#741)

### Security

- Directory tree walks now descend by file descriptor instead of by path. Copying skill sources, folding a stranded transcript directory into the durable store, and pruning empty directories each resolved a path, checked it, then handed the same path back to the kernel — so a directory swapped for a symlink in between redirected the operation, including one walk that removes directories. Each walk now opens its root once with `O_NOFOLLOW` and reaches every entry through that descriptor, so there is no second resolution to race. This also retires the dev/inode tripwire added in 3.10.0 for skill copies: the race it detected can no longer happen. Same-user hardening, not a privilege boundary. (#1066)

- llmenv now denies `index_repository` calls that carry a `name` when codebase-memory-mcp is active. The name overrides the project key the index is written under, and codebase-memory-mcp doesn't check whether that key already belongs to another repository — one call could replace an unrelated project's index with the current repo's data, with no prompt, since the tool is auto-allowed so the `SessionStart` auto-index doesn't need approval. Calls without `name`, llmenv's own included, are unaffected. See [MCP](https://phaedrus1992.github.io/llmenv/docs/mcp#the-index_repository-name-guard) (#1331)

- A blocked tool call now tells Claude why. The deny llmenv writes on `PreToolUse` used the field name `deniedReason`, which Claude Code doesn't read — the call was blocked but no reason reached the model, so it had nothing to go on but a retry. The field is now `permissionDecisionReason`. Affects every llmenv deny: read-once, the task-tracker redirect, and the new `index_repository` guard (#1331)

- opencode's hook bridge now passes a tool call's actual arguments. `tool.execute.before` was reading them from the wrong parameter, so `tool_input` was an empty object on every PreToolUse call, and `tool.execute.after` sent them as a JSON string rather than an object and dropped the tool result entirely. Any opencode hook that inspects tool arguments was seeing nothing (#1331)

### Changed

- Claude Code's session start now runs one `llmenv` process instead of two. The drift check was registered as its own `SessionStart` hook alongside `hook-run session_start`, so both fired and each re-parsed the config; the check now runs inside `hook-run session_start`. Behaviour is unchanged — the same restart hint appears on drift — and `llmenv check-stale` remains available to run directly. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#what-the-claude-code-adapter-emits) (#741)

- The `llmenv` crate's library surface is substantially narrower: ~300 items that were `pub` only because nothing had checked are now `pub(crate)` or private. The crate is published so the binary can be installed from crates.io, and its module tree exists to serve `main.rs` and the tests — it has never been a supported API, and the crate docs now say so explicitly. The four `llmenv-*` support crates are unaffected: they are real published libraries and their public API is excluded from this narrowing. (#1314)

### Fixed

- A pattern- or path-scoped permission rule targeting one of opencode's action-only keys (`TodoWrite`, `WebFetch`, `WebSearch`, and the native-only `question`/`doom_loop`) now fails the opencode render with an error naming the rule, instead of writing a value opencode's schema rejects. opencode discards the *entire* config file when any one key fails to decode and reports nothing, so a single scoped `WebFetch` rule silently voided every MCP server, LSP entry, and permission rule in the generated `opencode.json`. As with any adapter failure, other engines still regenerate and the previous `opencode.json` is left in place. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#the-opencode-adapter) (#1328)
- Two permission patterns for the same opencode tool that match some of the same inputs now fail the opencode render when the later-sorting one isn't the narrower of the two, instead of quietly reversing a rule. opencode applies the last matching rule in config key order and llmenv emits the pattern map sorted, so a `deny` written as `* --force*` paired with an `allow` on `git *` resolved to `allow` for `git push --force` — the deny never took effect. A wildcard baseline plus a narrower override still renders as before. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#the-opencode-adapter) (#1328)
- A `native_permissions.opencode` rule whose tool name carries stray whitespace (`webfetch (…)`) is now trimmed, and one with whitespace inside the name is rejected. Either used to render a permission key opencode never matches against a tool, so the rule silently had no effect. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#the-opencode-adapter) (#1328)
- The opencode permission ordering check now spans permission *keys*, not just patterns within one key. opencode wildcard-matches the key against the tool name too, so a `native_permissions.opencode` rule keyed `*` applies to every tool — and a wildcard `deny` could lose to a per-tool `allow` that sorts after it. A bare `*` deny-all baseline alongside per-tool rules is still accepted. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#permission-rules-opencode-cannot-represent) (#1344)
- A permission rule naming a tool an engine has no equivalent for is no longer silently dropped without a trace, but it doesn't warn on every `export`/`regenerate` either — the rule still applies to the engines that *do* have the tool, so it's working config. `llmenv doctor` names the engines that drop it, and [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#the-neutral-tool-vocabulary) documents the mapping and its gaps per adapter. A tool name that isn't in the neutral vocabulary at all is a config typo and *is* reported by `export`/`regenerate` — once per name, rather than once per rule per adapter. The neutral vocabulary and its per-engine mappings now live in one table, so opencode's and crush's no longer drift apart. `Skill` maps to opencode's `skill` key instead of being dropped, since it has an exact equivalent. (#1345, #1371)
- A tag or bundle name dropped for failing the charset/length/count rules is now reported with a visible `warning:` line naming it. Like the opencode case above, it previously went to a log level the default filter discards, so a tag that never activated any bundle looked like a bundle that simply didn't fire. Applies to `.llmenv.yaml`, `config.yaml`'s scopes, and `$LLMENV_EXTRA_TAGS`. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#project-markers) (#1345)
- A marketplace entry skipped for a missing or malformed `name`/`source`/`url`/`package` field is now reported visibly instead of at a discarded log level, so a plugin that never becomes available says why. (#1345)
- `llmenv prune` now exits non-zero when an entry could not be removed, cache entries and plugin cache entries alike. The per-entry failures were already printed, but the command still exited 0, so a scripted prune moved on with the cache still occupied. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#prune) (#1346, #1372)
- `llmenv regenerate` now exits non-zero when any engine's config could not be regenerated, naming the engines that failed. It previously exited 0 as long as one other engine succeeded, so a rejected config scrolled past as a warning above a success message while that engine kept its stale config. Every other engine is still regenerated. `llmenv export` deliberately keeps exiting 0 — it runs on every prompt — but now names the engines whose output is missing. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#when-one-engine-cant-be-rendered) (#1346)
- `llmenv prune` no longer stops at the first cache entry it can't remove. One undeletable entry — most often a directory another tool left without its owner write bit — aborted the whole pass with nothing but `Permission denied (os error 13)`, so nothing was collected and every later run failed at the same place. Prune reports the entry with its path, keeps going, restores write access to directories it created itself and retries, and treats anything left behind as a failure of the command. `doctor --gc` had the same fault and gets the same fix. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#prune) (#1372)
- Every filesystem error in the cache prune and GC walks now names the path it happened on, instead of surfacing a bare errno with nothing to act on. (#1372)
- `TMPDIR` (and `TMP`/`TEMP`/`CLAUDE_CODE_TMPDIR`) now point into the durable state directory instead of the per-hash cache folder. That folder is deleted by `llmenv prune` and replaced whenever a config edit mints a new shape hash, which left every already-running shell with `TMPDIR` pointing at nothing — silently, until something needed a temp file, and then as somebody else's error: a signed `git commit`, for instance, fails with `could not create temporary file: No such file or directory` and never mentions llmenv. The state directory is never pruned, so the path stays valid for the life of the shell. See [Environment variables](https://phaedrus1992.github.io/llmenv/docs/env-vars) (#1379)
- The forward-merge cascade now chains through each release branch — `release/3.x` into `release/4.x`, then `release/4.x` into `main` — instead of merging the pushed branch into every target independently. Merging into `main` directly meant `main` never received the intermediate branch's own commits from the cascade, and left the merge bases tangled so the next merge re-conflicted over the same files. It also resolves the version-manifest conflict that every forward-merge hits — two release lines always carry different versions, so `Cargo.toml`, `Cargo.lock`, and the four `crates/*/Cargo.toml` collided on every run and halted the cascade for a human. The target branch keeps its own version, but only after checking that the source changed nothing but version literals in that file, so a dependency edit can never be dropped silently. Only affects the release automation, not the shipped binary. (#1380, #1381)

## [3.10.0] - 2026-08-13

The task tracker grows up: `task add` now chains onto the last task in the session by default instead of creating an orphan (`--no-parent` opts out; #929), `task edit` mutates a task in place instead of delete-and-recreate (#930), and `task session summary` rolls a session's tasks and notes into one artifact (#931).

Most of this release is engine-rendering correctness fixes, concentrated in Crush and opencode: several `permissions.allow`/`deny`/`ask` rules were silently mapping to keys those engines don't have and so had no effect, Claude Code's own allow/deny conflicts now resolve deny-wins, `content` scopes now participate in precedence, and a `null` in any `native.<engine>` block now deletes the key on every write path instead of just some. New capabilities landed alongside the fixes: `output_styles` for Claude Code, a tiered permission policy for `codebase-memory-mcp` tools, and `native_default_models` for Crush's per-role model extras.

Security-wise, several more symlink gaps in skill-source copying and state-directory inheritance are closed — a symlinked skill source, output path, or `SKILL.md` is now rejected instead of followed (#1337, #1341).

Finally, `llmenv export`/the shell-hook flow is deprecated in favor of `llmenv launch <engine>`, landing in v4.0.0 — `export` keeps working until then (#1056).

### Added

- Opt-in cache hit/miss telemetry for the content-hash materialize cache, the merge-signature cache, the read-once dedup cache, and the plugin marketplace cache — one `[LLMENV_CACHE] <name> <hit|miss> <duration>ms` stderr line per cache lookup, gated behind the same `LLMENV_TRACE_TIMING` var that already gates hook-run's per-phase timing markers. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#profiling-cache-hitmiss-rates) (#1260)
- Opt-in per-MCP-call timing — one `[LLMENV_MCP_CALL] <tool> <duration>us` stderr line per MCP tool call (`icm_wake_up`, `icm_memory_recall`, `icm_memory_store`, etc.), gated behind the same `LLMENV_TRACE_TIMING` var. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#profiling-per-mcp-call-timing) (#1259)
- Opt-in memory-recall/context-size telemetry for `TurnStart` — one `[LLMENV_CONTEXT] recall_entries=N recall_bytes=N injected_entries=N injected_bytes=N advisory_stripped=N` stderr line, gated behind the same `LLMENV_TRACE_TIMING` var. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#profiling-memory-recall-and-injected-context-size) (#1261)
- `task add --no-parent` forces a top-level task, overriding the new implicit-chain default (see Changed below). See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#929)
- `llmenv task edit <id>` mutates an existing task in place — retitle it, re-parent or detach it, add/remove `blocked_on` dependencies, or add/delete a note — instead of requiring delete-and-recreate. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#930)
- `llmenv task session summary [<id>] [--format json]` rolls up a session's tasks, notes, and states into one artifact — e.g. for a memory write or a status report at the end of a session. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#931)
- The active-tag count is now also capped across every source combined (network/host/user/content scopes, `.llmenv.yaml`, `$LLMENV_EXTRA_TAGS`), not just per source — each could individually stay within its own 64-tag cap while the union still ballooned to several hundred, and every active tag becomes one recall query per turn. See [Concepts](https://phaedrus1992.github.io/llmenv/docs/concepts#project-markers) (#1041)
- `features.task_tracker.block_engine_task_tools` (default `true`) opts out of the #985 auto-injected `PreToolUse` block on Claude Code's native `TaskCreate`/`TaskList`/`TaskUpdate` tools, while keeping the rest of the task tracker (CLAUDE.md fragment, lifecycle reminders) active — for projects that genuinely use those native tools for multi-agent teammate coordination rather than solo step tracking. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featurestask_tracker) (#980)
- `native_default_models.<engine>` deep-merges onto the rendered per-role `default_models` block, giving Crush's per-role extras (`reasoning_effort`, `think`, `max_tokens`) a supported route into `crush.json` — previously there was no way to set them, since `models` is a modeled key `native.crush` rejects and `native_model_providers` merges onto the `providers` block, not `models`. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#model_providers--default_models) (#1031)
- Claude Code now renders a tiered allow/ask permission policy for `mcp__codebase-memory-mcp__*` tools, mirroring the ICM memory MCP's tiering — read-only/query tools and non-destructive mutations (`index_repository`, `ingest_traces`) are pre-approved by default, and the two genuinely destructive tools (`delete_project`, and `manage_adr` — an unversioned overwrite of the project's ADR with no history) ask. Every codebase-memory-mcp tool call previously prompted individually. Overridable per tier via the new `codebase_memory[].mcp_permissions`, same shape as `features.memory[].mcp_permissions`. Two known caveats documented alongside this: the pre-approved read tools aren't workspace-scoped (they can read any indexed project, not just the active one), and `index_repository`'s `name` override can clobber a different project's index without a prompt (tracked separately, #1331). See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featurescodebase_memory) (#1323)
- `output_styles`, a new capability for declaring Claude Code output styles (system-prompt tone/role/format changes, distinct from `CLAUDE.md`-style project knowledge) — materialized to `output-styles/<name>.md` with the `outputStyle` settings key set when exactly one is active. Every other engine (Crush, opencode) has no equivalent, so the same content renders as a generated skill instead, automatically — no config-author-side fallback logic needed. `llmenv doctor` flags `force_for_plugin` set outside a plugin bundle, since Claude Code only honors it for plugin-shipped styles. A style name colliding with a first-class, reserved, or plugin-projected skill name is rejected instead of silently overwriting (Crush) or being dropped by (opencode) that skill. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#output_styles) (#1130, #1333)

### Changed

- **Behavior change:** `llmenv task add` without `--parent` no longer creates a parentless task — it now defaults to the most recently created task in the same session, so a run of plain `task add`s forms an ordered chain by default. The chain never crosses sessions. Use the new `--no-parent` flag for a deliberate top-level task. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#929)
- **Behavior change:** the default cache-hashing mode (`normal`) now nests materialized folders by major version only (`<adapter>/<major>/<shape>`), not `major.minor` — a minor/patch upgrade reuses the existing folder instead of minting a new one and orphaning the old tree, since the manifest dotfile's content hash already drives drift detection and reconciliation regardless of version. Only a major version bump mints a new folder now. The old `major.minor` folders become unreferenced garbage, cleaned up by the existing age-based `gc`/`prune` retention — no dedicated one-time sweep was added, since that retention already covers it. Set `cache.hashing: strict` for the old per-minor-version isolation, or `loose` for none. See [Concepts](https://phaedrus1992.github.io/llmenv/docs/concepts#materialize) (#1263)

### Deprecated

- `llmenv export`/the shell-hook flow is deprecated, superseded by `llmenv launch <engine>` (#1056), a supervised, ambient replacement landing in v4.0.0. `export` keeps working through v4.0.0 — this is advance notice, not a removal. See [#1056](https://github.com/phaedrus1992/llmenv/issues/1056) for the replacement's design (no docs page yet; it hasn't landed).

### Fixed

- `llmenv regenerate` no longer leaves a 0-byte `CLAUDE.md` in the materialized Claude Code folder when there is no `AGENTS.md`/rules content and no fragment applies — the file is omitted entirely, and a copy left by an earlier render is cleaned up rather than going stale. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines) (#1262)
- A `null` in the catch-all `native.<engine>` block now deletes the key from the generated `settings.json` so the engine applies its own default, instead of emitting an explicit JSON `null`. This only ever showed up on keys llmenv renders itself (`autoMemoryEnabled`, `effortLevel`, `advisorSize`), which are emitted before the overlay precisely so `native` can override them; a `null` on any other key was already dropped. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#deleting-a-key-with-null) (#1264)
- The opencode adapter no longer leaves a 0-byte `AGENTS.md` in the materialized folder when there is no rules content — same fix as #1262, applied to the opencode adapter. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines) (#1269)
- The null-deletes-the-key fix from #1264 now also covers the other three catch-all write paths that could still emit an explicit JSON `null`: `.claude.json` (`native_mcp.claude_code`), `crush.json` (`native.crush`), and `opencode.json` (`native.opencode`). `.claude.json` mattered most — it is persistent user state, not a rebuildable cache folder, so a stray null there survived across renders instead of being rebuilt away. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#deleting-a-key-with-null) (#1270)
- `llmenv check-stale --auto-fix` now reports the same dead-config diagnostics `export`/`regenerate` already do (dead `native_*.<engine>` keys, Claude-only permission patterns under opencode) instead of silently re-materializing without them — the only remaining materialize path that skipped this call. See [Commands](https://phaedrus1992.github.io/llmenv/docs/commands#doctor) (#1075)
- `content` scopes now participate in scope-precedence resolution (ranked between `user` and `project`) and in `llmenv status scopes`'s listing — both previously omitted `content` entirely, so a bundle firing only via a `content` scope always lost every scalar capability conflict regardless of match specificity, and a configured content scope never showed up as active/orphaned in `status scopes`. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#precedence) (#845)
- A marketplace's `.claude-plugin/marketplace.json` entry with an npm-source object (`{"source": "npm", "package": ..., "version": ...}`) is no longer silently dropped while parsing — `llmenv plugin-sync`/`regenerate` used to report the plugin as "not found in marketplace manifest" even though the entry was present, just in a source shape llmenv didn't parse. llmenv doesn't clone npm sources itself — the target engine's own npm-install mechanism (e.g. Claude Code's `/plugin install`) resolves them directly from the cloned marketplace manifest. (#1014)
- A bundle's `bundle.yaml` can now declare `model_providers` and `default_models` — both were missing from the allowed top-level key list and hard-rejected as unknown keys, despite `Capabilities`'s own doc comments documenting bundle-level support for both. Found while adding `native_default_models` for #1031. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#model_providers--default_models) (#1031)
- A `permissions.allow` rule with a `pattern` or `paths` scope (e.g. `Bash` + `git status:*`) is no longer rendered to Crush's `allowed_tools` at all, instead of the `tool(pattern)`/`tool(path)` entry it used to produce. Source-verified against Crush's own matching code: `allowed_tools` only ever compares the bare tool name or a fixed `tool:action` string, never a command or path, so the scoped entry was already silently inert. Dropping it keeps Crush's deny-by-default behavior (the tool still prompts) instead of substituting a wider, unscoped grant for a narrower one that was never enforceable in the first place. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#the-crush-adapter) (#1306)
- An unscoped `permissions.allow` rule (e.g. `{ tool: Read }`) now actually grants what it says for Crush: the neutral tool name is translated to Crush's own identifier (`Read` -> `view`, `WebFetch` -> `fetch`, etc.) before rendering to `allowed_tools`. Previously the neutral name was rendered verbatim, which never matched anything in real Crush — its tool names are lowercase and not always a simple case change (source-verified against `charmbracelet/crush`'s tool registry). A neutral tool with no Crush equivalent (`Task`, `NotebookEdit`, ...) is dropped (logged, not silent) rather than rendering a name Crush ignores. **Review `permissions.allow`/`deny`/`ask` before upgrading if you use Crush**: an unscoped allow rule that previously matched nothing now grants that tool for real, and a tool named in both `allow` and `deny`/`ask` is correctly withheld (Crush has no `denied_tools` of its own, so this is now cross-checked on the neutral side) rather than the two rules coexisting as before. `Edit`/`MultiEdit` allow also implies file creation under Crush (its `edit`/`multiedit` tools create missing files and parent directories), unlike Claude Code's `Edit`, which requires an existing path. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#the-crush-adapter) (#1321)
- A tool listed in both `permissions.allow` and `permissions.deny` (or `ask` and `deny`) for Claude Code no longer lands in both permission buckets of the generated `settings.json`. Deny now wins outright for a directly conflicting rule, matching Claude Code's own deny > ask > allow resolution order — previously an existing property test's "buckets never overlap" invariant could be violated for this specific case (a plain rule, no native override involved), which meant one of the two conflicting entries could silently never fire. (#1322)
- A `permissions.allow`/`ask`/`deny` rule for `Write`, `MultiEdit`, or `LS` now maps to opencode's real permission keys (`edit`, `edit`, and `list` respectively) instead of `write`/`multiedit`/`ls`, which don't exist in opencode's schema — source-verified against opencode's own `permission.ts` config schema. Those three rules previously rendered a key opencode's permission check would never match, so they had no effect. A tool name with no confirmed opencode equivalent (e.g. `NotebookEdit`) is now dropped with a logged warning instead of guessing at a lowercase key — same principle as the Crush fixes above. (#1326)

### Security

- A skill source directory (first-class `skills:` entry, or one projected from a plugin's own `skills/` directory) that is *already* a symlink at the time llmenv checks it is now rejected instead of followed. A symlink swapped in after that check and before the copy is a separate race, not fully closed by this change (see the next entry) — needs a concurrent local write into a config-author-controlled path, not a privilege boundary. (#1337)
- Several more symlink gaps found while reviewing the fix above: a skill source path that changes filesystem identity (checked via dev/inode comparison, Unix only) during its copy now discards the copy and fails — a best-effort tripwire against a swap left in place, not a guarantee (an attacker who can observe copy completion and restore the original directory first is not caught; full closure needs `openat`-style filesystem-descriptor-relative I/O across every tree walk in the codebase, tracked separately as #1066). A symlink already present at a materialized output path or file llmenv owns (e.g. `skills/<name>` and everything under it) is now rejected instead of followed — previously `create_dir_owner_only`/`write_owner_only` would write through it. A symlinked `SKILL.md` at a skill's own root is now a hard error instead of being silently dropped from the copy (which used to produce a confusing "missing SKILL.md" failure later, and missed a case-insensitive match on filesystems like macOS's default); any other symlinked file is still skipped, now with a visible warning instead of a debug-only log line. `llmenv`'s own state-directory inheritance (`history.jsonl`, the MCP needs-auth cache) applies the same never-follow-a-symlink check on both the source and destination sides. (#1341)

## [3.9.0] - 2026-08-10

All bug fixes, no new features. The inherited-session-state work from 3.8.0
continues: Claude Code's own `session-logs/` now survives a cache-folder
change the same way `/resume` history and OAuth tokens already did (#1064),
and the macOS keychain write behind that OAuth login no longer passes the
secret through a child process's argv, closing a `ps`-visible exposure
window (#1061). Wraps up the #1139 memory-classification review: `hook-run`
now names the real cause — tag-inactive, no content directory, or a
rejected bundle name — instead of a generic "no memory backend" message
(#1140, #1142), and `llmenv status read-once` distinguishes an unreadable
cache dir from a genuinely empty one (#1180). Also fixes a symlink-hardening
gap in transcript inheritance (#1065), a byte-vs-character truncation panic
in session consolidation (#1166), unescaped control characters in
`doctor`/`export`'s printed config strings (#1076), and a
`features.repeat_detect` Stop-reminder that repeated forever instead of
backing off (#1247).

### Fixed

- `no memory backend active for this scope` no longer misreports a declared `features.memory` entry as "nothing declared" when the entry is simply gated on a `when` tag that isn't active right now — hook-run now reports that case distinctly, naming the affected `server_host`(s). `llmenv doctor --all`'s `disable_bundles` orphan check had the same "does it exist" instead of "is it tag-active" bug, including mis-attributing a disabled bundle as the cause when its only memory entry was itself tag-inactive — both are fixed the same way. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#project-markers) (#1140)
- The "bundle(s) X fired but have no content directory" hook-run message no longer claims that as the sole cause when a firing bundle was actually skipped for a rejected/unsafe name instead — the wording now covers both. (#1142)
- `llmenv status read-once` now shows `(unreadable)` instead of `(none)` when the ReadOnce cache directory exists but can't be read (e.g. a permission error) — the two used to look identical. `llmenv setup`'s project-config scan and `doctor`'s version-skew check now log a read failure there instead of silently showing nothing. (#1180)
- Folding a stranded transcript directory into the durable state store (`export`'s inherit step) no longer writes through a same-user-planted symlink. The copy fallback used when `rename` fails cross-device wrote through a symlink at the destination instead of replacing it, the newest-file comparison read a symlink's target's mtime instead of its own, and creating the destination directory silently succeeded when it already resolved through a symlink to somewhere else. Same-user hardening, not reachable privilege escalation. (#1065)
- Session consolidation no longer panics when the LLM backend returns a rule over 500 characters containing non-ASCII text. The truncation sliced by byte offset while the length bound is documented in characters, so a multi-byte character straddling that offset crashed the parse instead of truncating cleanly. (#1166)
- `llmenv doctor`/`export` no longer print config-derived strings (`native_permissions.*` keys, permission tool names and patterns, bundle/marketplace names, hook matchers) to a terminal without escaping control characters. Since #1072 widened validation to the merged manifest, these can arrive from a shared or marketplace `bundle.yaml` — a key or pattern containing an ANSI escape or a carriage return could rewrite or hide surrounding terminal output. (#1076)
- Stop losing Claude Code's own internal session logs (`session-logs/`, one file per calendar day) on every cache-folder change — the same silent-data-loss shape #1059 fixed for `/resume` transcripts, now covering this directory too. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#inherited-claude-code-state) (#1064)
- `features.repeat_detect`'s task-tracker Stop reminder no longer repeats forever. It already escalated to a `llmenv task wait` pointer once past `threshold` identical repeats, but kept repeating that same message every turn after — moot advice when none of the listed tasks belong to the current session (e.g. two sessions sharing a project), which had no legitimate way to stop the loop. Past `threshold * 3` repeats it now goes silent instead. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresrepeat_detect) (#1247)
- The macOS OAuth keychain write no longer passes the token through a child process's argv. It shelled out to `security add-generic-password -w <blob>`, which is readable via `ps` by other processes of the same user for the child's lifetime; it now calls the Security framework directly with the secret as an in-memory buffer. No new access was ever granted by the old path (anything running as this user could already read the keychain item outright) — this closes a process-accounting/monitoring exposure, not a privilege-escalation path. (#1061)

## [3.8.0] - 2026-08-10

Mostly a hardening release. A long directory-permission series locks down
nearly every cache/state directory llmenv creates to owner-only (`0700`),
and a parallel pass on the memory and consolidation lifecycle closes a
broadcast-kill hazard, several TOCTOU windows, and failure paths that used
to vanish into `/dev/null` or a debug-only log level instead of surfacing.
On the feature side: Claude Code's OAuth login (and third-party MCP server
logins) now survive a cache-folder change, `capabilities.permissions.preset:
safe-readonly` ships ready-made allow rules for read-only CLI tools,
`features.cd_guard` warns when a Bash command resets the shell's working
directory, and the task tracker gains `--force`, `blocked_on` enforcement,
and current-task lookups. Bundles disagreeing on the same scalar capability
at the same precedence now hard-error instead of silently picking a winner.

### Added

- Inherit the Claude Code OAuth token across cache folders, so a config edit or version bump no longer produces a login prompt. Previously only the account identity (`oauthAccount`) was inherited — the folder knew who you were but not that you were logged in. Covers both stores: `.credentials.json` on Linux/WSL and the macOS keychain item, whose service name embeds a hash of the config-dir path and so is no more stable across folders than a file. A live cached token is never overwritten by a stale folder's, and a folder's own token is never replaced. `llmenv login` captures the token too; `llmenv doctor` reports whether one is cached and whether it expired; `llmenv doctor --gc` drops the keychain item belonging to each folder it deletes. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#oauth-credential-inheritance) (#1057)
- Keep third-party MCP server logins (Slack, Notion, Linear, …) across cache folders. Claude Code stores those tokens under `mcpOAuth` in the same store as the login token, so they ride along with it — but a lapsed Claude login no longer discards them, since the two authenticate different things and expire independently. `mcp-needs-auth-cache.json` is inherited too, so Claude Code doesn't re-probe every OAuth server after a hash change, and `llmenv doctor` reports how many MCP tokens are cached. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#third-party-mcp-server-logins) (#1058)
- Warn about `native_<feature>.<engine>` keys no engine will ever read, instead of dropping them silently. A typo (`native_mcp.opencde`), or a key naming a real engine whose adapter doesn't read that map (`native_model_providers.claude_code`, `native_hooks.opencode`), used to parse, merge, and hash cleanly and then vanish. `llmenv export`, `llmenv regenerate`, and `llmenv doctor` now report both cases across every per-engine map, reading the merged config so keys contributed by a `bundle.yaml` are covered; `llmenv validate` fails outright on an unknown engine id. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#engine-keys-are-validated) (#1032)
- Flag `capabilities.permissions` patterns that use Claude Code's colon-prefix syntax (a trailing `:*` command prefix, or a `domain:`/`url:` filter) when opencode is also installed and enabled. opencode matches a pattern as a plain glob, so the rule never applies there — and a dead `deny` fails open, which the warning calls out specifically. Reported by `llmenv doctor`, `llmenv export`, and `llmenv regenerate`, for bundle-contributed rules as well as top-level ones. See [`doctor`](https://phaedrus1992.github.io/llmenv/docs/commands#doctor) (#838)
- Add `llmenv task ls --current-project` to narrow a task listing to the current project's tasks (any session ever tagged to it, open or closed), and `llmenv task show --current`/`--next` to jump straight to the task in progress (or the next actionable one after it) without hunting through `task ls` first. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#927, #928)
- Add `llmenv completions --install` to write a shell completion script straight to its standard directory ($BASH_COMPLETION_USER_DIR/`~/.local/share/bash-completion/completions` for bash, $ZSH_CUSTOM/`~/.zsh/completions` for zsh, `~/.config/fish/completions` for fish) instead of only ever printing to stdout — most users never discovered `completions` existed because wiring it up meant knowing the right path yourself. Auto-detects the shell from `$SHELL` when omitted, `--dir` overrides the target, `--force` allows overwriting an existing file. See [`completions`](https://phaedrus1992.github.io/llmenv/docs/commands#completions) (#756)
- Add `features.cd_guard`, a warn-only `PreToolUse` advisory on Bash commands that `cd`, on by default. "Shell cwd was reset to `<path>`" was the single most common non-empty Bash stderr signature across ~18k archived sessions (77 occurrences) — Claude Code resets the working directory after every Bash call that `cd`s, standalone or as the leading step of a compound command, silently breaking any following command that assumed the new directory. Prose guidance alone wasn't stopping it; this mechanizes the reminder instead, without ever blocking the call. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featurescd_guard) (#976)
- Add `capabilities.permissions.preset: safe-readonly`, a core-shipped bundle of `allow` rules (with `deny` companions closing the one dangerous flag each tool has) for the read-only CLI tools this project's own bundled rules already tell the agent to prefer — `rg`, `ast-grep`, `shellcheck`, `shfmt`, plus read-only `git status`/`diff`/`log`/`show`/`blame` and `ls`. `fd` is excluded: its own dangerous flag can hide behind a short-flag cluster in a way a `deny` glob can't catch. 272 of the "Claude needs your permission" prompts across ~18k archived sessions were for exactly these tools, because core shipped no default `allow` rules for them and every config had to reinvent its own. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#capabilities) (#975)
- `llmenv doctor` now flags a config that allows a legacy tool (`grep`, `find`) without also allowing the replacement this project's own rules recommend for it (`rg`, `fd`) — a cheap nudge toward the new `safe-readonly` preset for configs that haven't adopted it. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#capabilities) (#975)
- Add `features.memory[].wakeup_max_tokens` to control the size of the `SessionStart` wake-up pack. llmenv previously called `icm_wake_up` with no arguments at all, so icm's own MCP handler silently fell back to its hardcoded 200-token default instead of the 500 a user might expect from icm's own `config.toml` — that file is never consulted on this path. Set it explicitly to request a different budget; values outside `20`-`4000` (the range icm's handler clamps to) fail validation instead of being silently truncated. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresmemory) (#1216)

### Changed

- `llmenv task start <id>` now refuses to start a task with an unmet `blocked_on` reference instead of only warning and starting it anyway — `blocked_on` is an explicit dependency the user configured on purpose, so an unresolved one is a real ordering violation, not just untidy. Pass `--force` to override. A `blocked_on` reference is satisfied only once the target task *and every one of its descendants* are done, so blocking on a parent task alone covers its whole child set (e.g. several parallel sibling tasks) without a `block` edge per sibling. An undone `--parent` relationship is unaffected — it's organizational grouping, not an ordering guarantee, and now gets an explicit soft-block warning (starts anyway) where previously nothing checked it at all. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#1164)
- `llmenv task ls` now requires `--session <id>` or `--all` — it previously defaulted to listing every session's tasks across the whole store with no flag at all, easy to reach for by accident when only the current session's tasks were wanted. Pass `--all` to deliberately see everything. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands#task) (#1124)
- `hook-run` reuses the bundle-merge result from the last `regenerate`/`export` instead of redoing it on every invocation. The prior in-process merge cache (#813) never actually hit in real usage — each `hook-run` is a fresh subprocess — so the disk I/O and YAML parsing behind memory-backend resolution ran on every `SessionStart`/`TurnStart`/`SessionEnd`. It's now persisted to a small cache file keyed on bundle/config content, with a live merge as the fallback whenever that key doesn't match. See [Materialize](https://phaedrus1992.github.io/llmenv/docs/concepts#materialize) (#920)
- `LLMENV_TRACE_TIMING`'s per-phase marker now fires on every `hook-run` event, not just the ones that reach the full memory-dispatch stage (previously 4 of 11). Each field is present only for phases the event actually reached, so an early return still reports whatever `config_load`/`scope_eval` cost it incurred instead of nothing. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#profiling-hook-run-latency) (#1128)

### Fixed

- A bundle-contributed `features.memory` entry naming a `server_host` that has no entry anywhere in the merged `host:` table (top-level config.yaml plus every bundle) is now rejected at merge time instead of being accepted and only failing later, deep in hook-run's own MCP resolution — the same check `Config::validate()` already applied to top-level `features.memory` entries, extended to bundles. Found during review of #1216. (#1224)
- A bundle a project turns off via `disable_bundles` no longer contributes its `features.memory`/`host` entries to the ICM memory endpoint that lifecycle hooks resolve. `hook-run` computed its own firing-bundle set that honored tag matches and `enable_bundles` but skipped `disable_bundles`, so hooks could resolve memory against a bundle the materialized manifest had already excluded — and, for a project that set `disable_bundles`, the two disagreeing sets also meant the bundle-merge cache never hit. A disabled bundle is likewise no longer named in memory recall queries or in the context chunk stored in the backend. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#project-markers) (#1125)
- `no memory backend active for this scope` now says which of the four causes applies instead of one message for all of them: no bundles fired, nothing declares `features.memory`, a firing bundle has no content directory (so its `bundle.yaml` was never read), or the only bundle supplying memory is turned off via `disable_bundles`. `llmenv doctor --all` warns about that last case too — previously memory worked in `~/`, stopped the moment you `cd`'d into the project, and `doctor` stayed green. A top-level `features.memory` entry whose `server_host` lives in a disabled bundle's `host:` table now names the bundle in its error as well. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#project-markers) (#1131). Found during review of #1125.
- `llmenv doctor --all`'s `disable_bundles` orphan warning no longer contradicts itself when two or more bundles supply `features.memory` — it printed one "only supplied by bundle X" line per bundle, so two suppliers produced two mutually exclusive "only" claims in the same report. It now emits a single message naming every supplier. (#1139)
- A `bundle.yaml` llmenv can't parse or read no longer masquerades as "no memory backend configured". The bundle merge behind memory-endpoint resolution swallowed its error and defaulted to no bundle contributions, so a broken bundle file sent you off to read your scope config — the one place the problem wasn't. It now reports the parse failure. A failed merge-cache signature is logged rather than silently degrading the #920 optimization to unexplained hook latency. (#1132). Found during review of #1125.
- Detached memory children can no longer fail into `/dev/null`. Web-fetch memory stores, post-session consolidation, and detached transcript records were spawned with their stderr discarded, and the errors meant to compensate logged at a level the default filter drops — so any of them could fail with no trace anywhere. Their stderr now goes to `$XDG_STATE_HOME/llmenv/detached-hook.log` (owner-only, rotated at 512 KiB), and their failures log at error level, mirroring the fix #1086/#1091 shipped for the mcp-proxy and indexer logs. See [Troubleshooting](https://phaedrus1992.github.io/llmenv/docs/troubleshooting#memory-backend-issues) (#1133). Found during review of #1125.
- `llmenv doctor` no longer reports `native_permissions.opencode` and `native_permissions.crush` as orphaned keys. The orphan check hardcoded `claude_code` as the only engine name, so the two newer adapters' own permission overrides were flagged even though both adapters read them. It also no longer treats an MCP server name as a valid `native_permissions` key — that map is keyed by engine, so such a key was itself dead config. (#1032)
- `llmenv doctor`'s engine binary check no longer skips engines added after it was written; it now walks the adapter registry instead of a hardcoded `crush`/`opencode` list. (#1032)
- `llmenv setup` no longer skips engines added after it was written. Both `probe_engines` (which checks `PATH` for installed engines) and `compute_disabled_engines` (which computes the resulting `disabled_engines` config) hardcoded the same three-engine list rather than reading the adapter registry, so a new adapter wouldn't be offered by the wizard and could end up explicitly disabled even with its binary installed. Same bug class as #1032. (#1074)

- `llmenv statusline` no longer vanishes when `config.yaml` won't parse. It rendered nothing at all — the command exited non-zero with empty stdout and the parse error went only to a stderr the engine discards, so a YAML typo silently blanked the status line in every open terminal with no signal anywhere. It now exits 0 and renders `⚠️ llmenv: config error — run 'llmenv doctor'` instead. See [`statusline`](https://phaedrus1992.github.io/llmenv/docs/commands#broken-config-renders-an-error-row) (#1052)

- An IPv6 `memory.listen_host` no longer starts a proxy llmenv can never see. The bind address was assembled as `{host}:{port}`, giving `::1:9092` — which the liveness probe can't parse, since IPv6 needs bracketing. So the proxy started, went undetected, and every following export waited out the bind window, reported "did not bind", and started another one. The address is now built (and parsed) through `SocketAddr`, so the two can't disagree. Found during review of #1084–#1086. (#1087)
- A `^C` (or a dropped SSH session) while `mcp-proxy` was starting no longer disables the memory backend permanently. `llmenv export` runs in the shell's foreground process group, so it died holding its spawn lockfile — and with no staleness check, every later export failed against a file most users had never heard of. The lock now records its holder and is reclaimed when that process is gone. A concurrent export during a cold start also waits for the first one's proxy instead of immediately reporting a lockfile error. Found during review of #1084–#1086. (#1087)
- `mcp-proxy` startup failures are diagnosable again. The proxy's stderr went to `/dev/null`, so a proxy that wouldn't start produced only "did not bind … check that the port is free and mcp-proxy is correctly installed" — advice that named two causes that were both wrong in practice, while the real one (an `ImportError` from `mcp-proxy`'s open-ended `mcp` requirement) was only visible by re-running the command by hand. Its stderr now goes to `$XDG_STATE_HOME/llmenv/mcp-proxy.log` (owner-only, rotated at 1 MiB), the failure warning quotes the tail of that log, and the speculative hints are gone. See [MCP Servers and the Memory Backend](https://phaedrus1992.github.io/llmenv/docs/mcp#proxy-lifecycle-on-the-server-host) (#1086)
- `llmenv export` no longer warns that `mcp-proxy` failed to start when it started fine. The post-spawn check slept a fixed 300 ms and probed once, but a real proxy takes ~0.55 s to bind (~2 s via `uvx`, which pays uv's resolve cost) — so every cold start printed a bind-failure warning and deleted the pidfile, while the proxy it had just launched came up moments later and kept running, orphaned. llmenv now polls for the bind every 50 ms for up to 5 s, and reports a proxy that exits before binding immediately rather than waiting the budget out. See [MCP Servers and the Memory Backend](https://phaedrus1992.github.io/llmenv/docs/mcp#proxy-lifecycle-on-the-server-host) (#1084)
- Stop recording a dead pid as the running `mcp-proxy`, and stop launching a second proxy when the first is already serving. Liveness required *both* a pidfile and a listening port, so a live proxy whose pidfile went missing read as dead: llmenv spawned a replacement that died instantly on the taken port, wrote that dead child's pid to the pidfile, and then saw the *original* proxy answer its probe — reporting success. The pidfile was left permanently wrong but non-empty, which the old check read as proof of life forever, and the "listen_host is '0.0.0.0'" warning fired on a run that started nothing. The bind address is now the sole liveness signal; the pid is written only after the bind is confirmed and the child is confirmed alive, and a pidfile naming a process that isn't running is cleared. See [MCP Servers and the Memory Backend](https://phaedrus1992.github.io/llmenv/docs/mcp#proxy-lifecycle-on-the-server-host) (#1085)

- Stop losing `/resume` history on every cache-folder change. Claude Code keeps its transcripts in `projects/` inside `CLAUDE_CONFIG_DIR`, so a config edit or version bump left the session list empty. `projects/` now lives once in the durable state dir with each folder symlinked to it, and `history.jsonl` is copied in when a folder has none. Transcripts stranded by the old behavior are folded into the shared store on first run, newest copy of a session winning. The previous `migrate_ephemeral` mechanism only ran in `strict` hashing mode and scanned the wrong directory level, so on the default mode it never migrated anything. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#inherited-claude-code-state) (#1059)

- A cached ICM transcript session id is no longer trusted forever. Session logging correlates each Claude Code session with an ICM transcript session, recorded once and reused on every later hook event — but if ICM restarted or pruned that session in between, the stale id was replayed with no recovery short of restarting `llmenv`. It's now revalidated once per launch (at `SessionStart`) before being trusted, and a failed revalidation re-establishes a fresh session instead. Found during review of #1087. (#1090)
- A failing `codebase-memory-mcp` index run is diagnosable again instead of leaving nothing to look at. Indexing a repo can take minutes and runs detached so it never blocks `SessionStart`, but its stderr went to `/dev/null` — so a failure partway through was invisible. It's now captured to `<index_path (or its default)>/index.log`, size-bounded and owner-only, mirroring the same fix #1086 shipped for the mcp-proxy log. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featurescodebase_memory) (#1091). Found during review of #1087.
- A stale cached MCP session id is recovered from instead of replayed forever. `llmenv`'s MCP HTTP client caches the `Mcp-Session-Id` a server hands out on `initialize` and reuses it on every call — but a server restart or session expiry made every later call fail (HTTP 400/404) with no recovery short of restarting `llmenv`. It now clears the cache and re-initializes once before giving up. Found during review of #1087. (#1094)
- A locked macOS keychain no longer reads as "no credential stored". `security find-generic-password` failed with its stderr discarded, so a keychain awaiting unlock and a genuinely absent credential looked identical — both silently degraded into an unexplained re-login prompt. Any lookup failure other than the documented "item not found" exit code now surfaces as an error naming the likely cause. `security add-generic-password` failures also report the tool's own diagnostic instead of just a status code. Found during review of #1087. (#1092)
- Post-session consolidation no longer leaks a `claude` subprocess on every LLM-call timeout. The 120-second call to `claude -p` ran without `kill_on_drop`, so a timeout dropped the process handle without terminating it — each one potentially holding an open API session. Same root cause as the `mcp-proxy` orphan #1087 fixed. Found during review of #1087. (#1093)

- A set-but-empty `LLMENV_STATE_DIR`, `LLMENV_CONFIG_DIR`, or `CLAUDE_CONFIG_DIR` (e.g. from a stray `export FOO=` in a shell profile) is no longer treated as a real override. It resolved to a relative path, scattering the task tracker's `tasks/*.json`, the statusline's usage-delta cache, or `llmenv-status.json` into whatever directory the process happened to run from instead of the intended state/config/cache location — invisible to every later command run from elsewhere. All three now fall through to their documented default, same as when the variable is unset. Found during pre-pr-review of #1109. (#1111)
- `TaskList`/`TaskCreate` no longer report an unreadable task or session store as an empty one. `list_tasks`/`list_sessions` collapsed a genuine read error (permission denied, a bad mount, an `LLMENV_STATE_DIR` pointing at a file) to the same empty result as "nothing tracked yet," so `TaskList` denied with a false "(no tasks tracked yet)" and `TaskCreate` could auto-start a second session on top of the store it couldn't read — both now surface the real error and point at `llmenv task` for a manual fallback instead. Found during pre-pr-review of #1109. (#1112)
- The task/session store's directories and its lock file are now created owner-only (`0700`/`0600`) from the moment they're created, instead of at the default (often world-readable) permissions and narrowed only later. Found during pre-pr-review of #1109. (#1113)
- `write_owner_only_atomic`'s parent directory is now owner-only (`0700`) at every level, not just the immediate parent, and a directory that already existed at a looser mode is hardened too. It used to `create_dir_all` the parent (default umask, typically `0755`) and chmod only that immediate parent afterward — a TOCTOU window, and a permanent world-readable state for any intermediate ancestor the chmod never touched, or any directory created before this hardening existed. Found during pre-pr-review of #1177. (#1178)
- A set-but-empty `HOME` (e.g. from a stray `export HOME=` in a shell profile) is no longer treated as a real value. `expand_tilde` expanded `~/rest` to `/rest` — anchored at the filesystem root — instead of leaving it unchanged like an unset `HOME`; the interactive setup wizard's config/plugin scanning and project-tag/scope discovery had the same gap. Same bug class as #1111. Found during pre-pr-review of #1177. (#1179)
- Five more state/cache directories are now created owner-only (`0700`): `mcp-proxy`'s pidfile/lockfile parent and its bounded-log directory, the session-log append directory, the throttle usage-cache directory, and the durable materialization state dir (plus every configured tool's subdirectory). Same bug class as #1178. Found during pre-pr-review of #1184. (#1186)
- `llmenv doctor --all` now flags a network scope whose `match` has no `gateway_mac` as an orphan that can never activate. The matcher only evaluates `gateway_mac`; `ssid`/`cidr` are accepted by the config schema and documented as fields, but silently ignored — so a scope keyed only on `ssid`/`cidr` never fired, with no signal anywhere short of reading the docs. See [Getting Started](https://phaedrus1992.github.io/llmenv/docs/getting-started#common-first-errors) (#1051)
- Five more directories are now created owner-only (`0700`): the bundle materialization cache root, the `read_once`/`repeat_detect` hook state directories, the plugin/marketplace cache root, and the config directory created by both `llmenv init` and the `llmenv setup` wizard (two separate call sites doing the same thing). `open_bounded_log`'s directory-hardening and file-open are now one atomic call instead of two, so a hardening failure (e.g. `EPERM` chmod'ing a directory owned by another uid) can no longer open the log inside an unhardened directory unnoticed. Same bug class as #1178/#1186. Found during pre-pr-review of #1186's own PR. (#1196)
- A user-configured `features.codebase_memory.index_path` is no longer forced to `0700`. Since #1186, indexing forced that permission unconditionally, which broke setups sharing the directory with a `codebase-memory-mcp` process running under a different uid (separate service account, differently-mapped container) — indexing then failed with an `EACCES` visible only via debug logging. Only llmenv's own default state-dir-rooted cache directory is still hardened; an explicit `index_path` override now keeps whatever permissions its owner already gave it. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featurescodebase_memory) (#1196)
- A timed-out post-session consolidation call no longer orphans `claude -p`'s own descendants. #1093 made a timeout kill the direct `claude -p` child instead of leaking it, but `kill_on_drop` only signals that one pid — any MCP servers or tool subprocesses `claude -p` spawned kept running. It's now spawned into its own process group, and a timeout kills the whole group via a direct `kill_process_group` syscall instead of shelling out to `kill` — closing both a several-ms pid-recycling race in that fork+exec window and a broadcast-kill hazard, where the group-kill's `pid <= 0` guard let `pid == 1` through and the kernel treats a negated `1` as "every process the caller may signal" rather than "process group 1". Found during pre-pr-review of #1163, and again during pre-pr-review of this fix's own PR. (#1165)
- Four more directories are now created owner-only (`0700`): the bundle materialization cache root under the default hashing mode (#1196 only reached the less-common strict mode's cache root, leaving the default mode unprotected — `cache_root` is now hardened unconditionally before any mode-specific branch, including Strict's early return, rather than only the `dest` path beneath it), the statusline widget's PR-lookup and usage-delta caches, `llmenv doctor`'s cache-directory-writable check, and the plugin-payload cache directory. As with `index_path` in #1196, hardening only applies when the check itself creates the directory — an already-existing cache dir owned by a different uid (a separate service account, a differently-mapped container) keeps whatever permissions its owner gave it instead of being forced. Same bug class as #1178/#1186/#1196. Found during pre-pr-review of #1196's own PR. (#1198)
- Two bundles at the same scope precedence disagreeing on `effort_level`, `advisor_size`, `auto_memory_enabled`, or any `features.*` scalar (`slippage`, `context_mode`, `upgrade`, `read_once`, `task_tracker`, `repeat_detect`, `cd_guard`) now hard-errors naming both, instead of silently picking whichever contributor happened to be seen last. `default_mode` already had this protection; the shared resolver backing every other scalar didn't, an undocumented gap from the documented "same-precedence disagreement is a hard error" merge policy. (#1215)

## [3.7.0] - 2026-07-28

Mostly config-schema hardening: `native.<engine>` fragments now reject malformed
shapes and point at the right escape hatch instead of silently dropping config,
and tags/bundle names are validated instead of failing silently deep in ICM.
Also ships opencode model-provider rendering parity with Crush, an on-by-default
repeat-loop guard (`features.repeat_detect`), `LLMENV_EXTRA_TAGS` for
tag-activation without a committed marker file, and a 1997 GeoCities-style
retro skin for the docs site.

### Added

- Give the docs site (`website/`) a 1997 GeoCities-style retro skin — dark black-and-gold theme, tiled background, marquee banner, under-construction badge, and a per-browser hit counter, all checked against WCAG AA contrast. Site-only change; no `llmenv` CLI/config behavior affected. (#1027)
- Add background MIDI music to the docs site, playing continuously while browsing. Includes a fixed mute/play toggle per WCAG 2.1's audio-control requirement, since browsers already block true autoplay until the visitor interacts with the page. (#1027)
- Add model provider configuration rendering to the opencode adapter — `capabilities.model_providers`/`default_models` now render into `opencode.json`'s `provider`/`model`/`small_model` fields, matching the existing Crush support. `api_type` maps to the AI SDK package name opencode expects (e.g. `openai` → `@ai-sdk/openai-compatible`); `default_models`'s `large`/`small` roles map to opencode's two default-model slots. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration) (#1004)
- Add `capabilities.native_model_providers.<engine>` — the escape hatch for provider keys opencode and Crush accept but `capabilities.model_providers` has no field for (opencode's per-model `reasoningEffort`, say). Deep-merges onto the rendered provider block, and renders on its own so a hand-written provider survives `llmenv regenerate`. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#native_model_providersengine) (#1008)
- Add `features.repeat_detect`, an engine-neutral guard against stuck-loop behavior, **on by default**. Covers two cases: a model repeating the identical tool call `threshold` times in a row (default 3), and — the more common real-world trigger — a model ignoring the task tracker's "you still have a task in progress" reminder every turn instead of pausing it. Both surface an advisory (the tool-call case nudges trying something else; the reminder case points at `llmenv task wait <slug> "<reason>"`) rather than blocking anything, and it fires for any adapter/model since it lives in the shared lifecycle-hook layer rather than per-adapter code. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresrepeat_detect) (#1006)
- Add `LLMENV_EXTRA_TAGS`, a comma-separated env var that unions extra tags into the active scope tag set — works with or without a committed `.llmenv.yaml`, for cases like a client repo you can't add config files to, a throwaway clone, or a personal-only tag you don't want to share via a checked-in file. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#activating-tags-without-a-committed-marker) (#1020)

### Changed

- The task-tracker redirect messages for Claude Code's built-in `TaskCreate`/`TaskUpdate` now mention `llmenv task wait|block`, not just `start|note|done`, so the agent is pointed at the full command set instead of just the original three. Also trimmed the redirect and Stop-hook wording (`stop_hook_reminder`) to cut repeated boilerplate on every turn/call, and shrank `skills/llmenv/references/task-tracker.md` from 97 to 29 lines to match its sibling reference files. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands) (#994, #995)

### Fixed

- Rejecting a modeled key in `native.<engine>` pointed you at `native_<key>.<engine>` as if that field always existed — for `provider`, `model`, `lsp`, and `instructions` it never did. The error now names the one hatch that applies, or the neutral `capabilities` field when there is none. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines) (#1008)
- A `native_*.<engine>` fragment that wasn't a mapping (usually a YAML indentation slip) silently deleted the whole block it was meant to merge into and exited 0 — taking any neutrally-declared MCP servers or hooks with it. It now errors, naming the field and the shape it got. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines) (#1008)
- The SessionStart/Stop task-tracker reminders scoped `wip` tasks to the current project but not the current session, so an agent in one terminal could be nudged with directive "keep working — don't stop mid-task" language about a task a completely different, concurrently-running session owned — risking two agents driving the same branch/PR at once. Each task in the reminder now names the session that started it, and the wording never presumes ownership: it conditions resuming or finishing a task on the agent actually recognizing it as its own earlier work. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands) (#1028)
- `Capabilities::is_empty()` never checked `features.codebase_memory`, so a config fragment whose only content was a `codebase_memory` entry was silently reported as empty — dropping it wherever `is_empty()` gates rendering/merging. It now accounts for `codebase_memory` like every other feature list. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#featurescodebase_memory) (#1021)
- `merge_capabilities` hardcoded `advisor_size` to `None`, so setting `advisor_size` in any bundle or scope silently never reached the generated engine settings. It's now resolved by highest-precedence-wins like every other scalar capability field. Found during pre-pr-review of #1025.
- Document `capabilities.model_providers`/`capabilities.default_models` in the configuration reference — the schema has supported custom model-provider endpoints and role-keyed default models for several releases with no user-facing docs. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration) (#994)
- `llmenv materialize`'s `opencode.schema.json` sidecar — documented as shipping back in 3.3.0 (#660) but never actually wired into the crate — now really gets written alongside `opencode.json`, which now points its own `$schema` field at the sidecar instead of opencode's hosted schema. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines#what-the-opencode-adapter-emits) (#1001)
- `docs/env-vars.md` documented `LLMENV_ACTIVE_TAGS`/`LLMENV_ACTIVE_SCOPES`/`LLMENV_ACTIVE_BUNDLES` as colon-separated; the code has always joined them with commas. Corrected while adding docs for `LLMENV_EXTRA_TAGS` (#1020)
- A tag (or bundle name in `enable_bundles`/`disable_bundles`) from `.llmenv.yaml`, `config.yaml`'s scopes, or `$LLMENV_EXTRA_TAGS` containing anything outside alphanumeric/`-`/`_` used to pass through unnoticed until ICM's recall query rejected it — silently disabling memory recall/store *and* session logging for the rest of the session, with no visible error. Tags and bundle names are now validated (and length- and count-capped) where they're created; invalid or excess entries are dropped with a `tracing::warn!` (visible with `RUST_LOG=warn`) instead. See [Configuration](https://phaedrus1992.github.io/llmenv/docs/configuration#project-markers) (#1035)
- The MCP docs page linked the `memory:` config reference at a nonexistent anchor (`configuration#memory`), dropping readers at the top of the Configuration page instead of the `features.memory:` section. See [MCP Servers and the Memory Backend](https://phaedrus1992.github.io/llmenv/docs/mcp) (#1037)

## [3.6.1] - 2026-07-24

A bug-fix and small-UX patch centered on the task tracker: Claude Code's built-in task tools now feed the `llmenv task` tracker instead of bypassing it, `task ls` output is grouped and filterable, and reminders no longer leak across projects. It also fixes feature-enabled MCP permission precedence on Claude Code and trims per-session context bloat — the statusline `{pr}` and `branch` widgets self-resolve their PR under engines that don't send one, rendered hooks no longer fire twice per event, and the ICM memory injection stays silent when the store is empty. Adds the opencode adapter, stale MCP server pruning, and tiered MCP permission rules for built-in servers.

### Added

- Add Opencode engine adapter (`src/adapter/opencode.rs`) — full feature parity with the Claude Code adapter: renders `opencode.json` (MCP, LSP, permissions, env vars), `AGENTS.md` with frontmatter translation, rules, and a JS hook bridge shim that maps Opencode plugin events to llmenv hook subprocess calls with Claude-shaped stdin payloads. Plugin content (skills, commands, agents, MCP) from Claude Code bundles is translated into Opencode-native forms ([#657](https://github.com/phaedrus1992/llmenv/issues/657))
- Add model provider configuration rendering to the Crush adapter — `capabilities.model_providers` and `capabilities.default_models` are now rendered into `crush.json` ([#682](https://github.com/phaedrus1992/llmenv/issues/682))
- Add stale MCP server pruning to the Claude Code adapter — servers previously owned by llmenv but absent from the resolved set are removed from `.claude.json`, preserving user-added servers ([#739](https://github.com/phaedrus1992/llmenv/issues/739))
- Add tiered MCP permission rules for built-in servers (ICM, context-mode) — read-only tools are auto-allowed, mutation tools prompt the user, and destructive tools are denied, matching the sensitivity tier of each tool ([#694](https://github.com/phaedrus1992/llmenv/issues/694))
- `llmenv task ls` human output now groups tasks by session (current-project sessions first), indents subtasks under their parent, prefixes each row with a state glyph + label, and annotates blocked tasks with their `blocked_on` refs; new `--state <open|wip|waiting|done>` (repeatable) and `--hide-done`/`--active` filters compose with `--session` and apply to `--format json` too. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands) (#926)
- Feature-enabled MCPs (`features.context_mode`, `features.memory`) now take a `mcp_permissions` override to customize the read-only/mutation/destructive tier→action policy per feature. See [`mcp_permissions`](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresmcp_permissions) (#946)

### Changed

- The bundled `llmenv` skill's task rules now guide agents to link tasks liberally with `--parent` (ordered decomposition) and `block --on` (real dependencies) and to record milestones, design rationale, and failures with `task note`. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands) (#932)

### Fixed

- Fix opencode hook shim generating misleading warning when bundle path resolution fails — diagnostic now correctly describes stale or restructured bundles ([#769](https://github.com/phaedrus1992/llmenv/issues/769))
- Fix `split_frontmatter` crash on empty/single-delimiter input in the opencode adapter ([#769](https://github.com/phaedrus1992/llmenv/issues/769))
- Fix silent `remove_file` error discard in claude_code companion file cleanup — now emits `tracing::warn!` on failure
- Add `tracing::warn!` diagnostics to `read_owned_servers` I/O and parse error paths
- The task-tracker Stop hook no longer re-injects the `waiting`-task FYI every turn; `waiting` tasks are now silent on Stop and surface only in the SessionStart reminder. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands) (#933)
- `llmenv task add` no longer warns "you have N task(s) already in progress" for `waiting` tasks — only genuinely `wip` tasks count, since starting new work alongside a task paused on external input is legitimate (#933)
- The statusline `{pr}` widget no longer renders empty under engines (like Claude Code) that don't send a `pr` field — it now self-resolves via `gh pr view` for the current branch, cached briefly so it doesn't shell out on every render. See [`statusline:`](https://phaedrus1992.github.io/llmenv/docs/configuration) (#950)
- The task-tracker Stop hook's `wip` reminder and SessionStart's `waiting` reminder no longer leak across projects sharing the same task store — a `wip`/`waiting` task from one project no longer nags a hook running in another. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands) (#949)
- Feature-enabled MCP permissions (context-mode, ICM) no longer conflict between a wildcard allow and per-tool tier rules; Claude Code's `deny > ask > allow` precedence was silently shadowing the wildcard, so mutation tools prompted on every call and destructive tools were blocked outright even with the feature enabled. Default policy now allows read-only and mutation tools without prompting, and asks before destructive ones. An explicit `native_permissions` rule on a built-in MCP tool now takes precedence over the tier default for that tool (`deny > ask > allow`), rather than emitting a competing entry. See [`mcp_permissions`](https://phaedrus1992.github.io/llmenv/docs/configuration#featuresmcp_permissions) (#946, #972)
- The statusline `branch` widget's PR hyperlink no longer stays inert under engines (like Claude Code) that don't send a `pr` field — the branch text now links to the current branch's PR via the same self-resolving `gh pr view` lookup the `{pr}` widget uses (#950), sharing its short-lived cache. See [`statusline:`](https://phaedrus1992.github.io/llmenv/docs/configuration) (#973)
- Rendered `settings.json` no longer lists each hook twice for the same event on a first or strict render — the freshly generated hooks doc is now deduped at generation time (the same strip-nulls-then-dedup pass `reconcile` already applied when a prior file existed), so each guard fires once per event instead of launching two (or, for dual-interpreter guards, four) processes per tool call (#977)
- The ICM memory injection no longer adds a `No memories found` block or a "consider saving" nag to the context on every prompt when the store is empty — advisory-line stripping is now case-insensitive to server wording, and a recall left with only advisory/blank lines injects nothing (#978)
- With the task tracker enabled, Claude Code's built-in `TaskCreate`/`TaskList`/`TaskUpdate` tools are now redirected into the `llmenv task` tracker instead of Claude's ephemeral task state — `TaskCreate` records a real task (auto-starting a session when none is open), `TaskList` returns the tracker's view, and `TaskUpdate` maps status to start/done/delete. Previously the agent's built-in task tools bypassed the tracker, so it sat mostly unused. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands) (#985)
- Features set at the root of `config.yaml` (`features:`) are no longer silently dropped from the generated engine config. `build_manifest` only fed `merge()` the `capabilities:` block, so a root-level `task_tracker`, `slippage`, or `context_mode` (incl. its `mcp_permissions` override) never reached the manifest that renderers gate on — the task-tracker hooks, slippage guardrails, built-in skill reference docs, and MCP-permission overrides could all silently go missing. Root `features:` now folds into the merged manifest (root wins over bundle-contributed values) (#987)
- A hook removed from your config no longer lingers in the generated `settings.json`. `reconcile` unions rendered hooks with what's already on disk (to preserve hooks a plugin self-registers at runtime), which meant a hook llmenv *used to* render but no longer does was kept forever. llmenv now records the hooks it renders and, on the next render, purges its own dropped hooks while still preserving genuinely-foreign ones (#991)

## [3.6.0] - 2026-07-22

3.6.0 includes three new engine-facing pieces — an in-engine task tracker, a first-class `llmenv statusline` subcommand, and a third supported engine (opencode, alongside Claude Code and Crush) — plus a `codebase-memory-mcp` integration.

A string of hook-run perf work landed too: single-walk `scope.content` matching instead of one walk per matcher, `uname(2)` instead of shelling out to `hostname`, memory-recall dedup, and cutting redundant `config.yaml` re-parses and per-invocation clones/reads/stats across hook-run, export, and regenerate.

On the fix side: opencode permission precedence and malformed-rule handling, skill-frontmatter YAML escaping for control chars and Unicode noncharacters, several `read_once`/session-log ordering bugs, and null-valued hook keys leaking into generated engine configs.

### Added

- Add an in-engine task tracker (`llmenv task add|start|done|wait|ls|show|note|block|clear`), off by default. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands) (#231)
- Add mandatory, project-tagged task sessions: every task belongs to a session, each session is tagged with the project it started in, and any number can be open at once. `task session start` surfaces an existing same-project session with a `--resume`/`--replace`/`--new` checkpoint instead of colliding; sessions carry a `--description`, and `task session ls` lists the open ones for recovery after a context compaction. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands) (#905)
- Add an `llmenv` skill materialized into every engine (Claude Code, opencode, Crush) with a reference file per enabled built-in (task tracker, memory, context-mode, codebase-memory), replacing the old Claude-Code-only task-tracker CLAUDE.md fragment. See [`task`](https://phaedrus1992.github.io/llmenv/docs/commands) (#905)
- Add a first-class `llmenv statusline` subcommand with 21 configurable widgets, replacing the old ad hoc status line. See [`statusline:`](https://phaedrus1992.github.io/llmenv/docs/configuration) (#836)
- Opt-in per-phase hook-run timing via `LLMENV_TRACE_TIMING` — emits phase durations as one `llmenv-trace {json}` stderr line, off by default
- `llmenv doctor` flags `hook.matcher` values shaped like file globs (e.g. `*.rs`) — Claude Code only matches `hook.matcher` against tool name, so these silently never fire (#837)
- Add `features.codebase_memory`, a first-class integration for [codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp). See [MCP servers](https://phaedrus1992.github.io/llmenv/docs/mcp) (#365)
- Add the opencode adapter — `opencode` is now a third supported engine alongside `claude_code` and `crush`, at near-parity with Claude Code. See [Engines](https://phaedrus1992.github.io/llmenv/docs/engines) (#876)

### Changed

- Hook-run performance: single-walk `scope.content` matching instead of one walk per matcher (#703), `uname(2)` instead of shelling out to `hostname`, memory-recall dedup for repeated blocks, and fewer redundant `config.yaml` re-parses/clones/reads/stats across hook-run, export, and regenerate

### Fixed

- Bundle/user hooks no longer emit null-valued `tool`/`command` keys into the generated Claude Code or Crush config (#720)
- Skill frontmatter `name`/`description` containing control characters or Unicode noncharacters no longer produces invalid YAML when auto-quoted (#859, #873)
- `features.read_once` no longer silently drops Debug-level session-log capture for `PreToolUse` events (#864)
- A computed `read_once` deny/advisory result is no longer discarded if an unrelated hook-run pipeline error occurs afterward (#867)
- `SessionEnd` session-log capture is no longer skipped when the redundant-store dedup check fires (#866)
- opencode adapter: a native `allow` rule no longer silently overrides a structured `deny` rule for the same tool+pattern (#877); a malformed native permission rule string no longer falls back to wildcard-allow (#882)
- A hook whose handler `type` doesn't match its populated field now fails config load with a clear error, instead of silently loading as a no-op (#851)
- A computed `read_once` deny result is now always enforced (was only guarded by `debug_assert!`, a no-op in release builds) (#868)
- `config.yaml` now rejects a duplicate `scope.content` id, matching the existing `network`/`host`/`user` check (#843)
- Claude Code adapter: a `Write` permission rule is now rewritten to `Edit` before reaching `settings.json`, matching Claude Code's own deprecation (#888)
- opencode/crush plugin materialization no longer fails with a missing `install_location` when `cache.remote_sync: false`
- The `icm` statusline widget always rendered empty — its parser expected JSON, but the underlying tool returns plain text (#903)
- The `config_stale` statusline widget ignored a custom icon override unless a custom `format` was also set (#904)
- Sync-state, marketplace-manifest, and MCP-proxy pidfile reads now surface non-`NotFound` I/O errors (e.g. permission denied) instead of masking every stat failure as "file absent" (#893)
- `llmenv memory diff` no longer risks overwriting the snapshot baseline when a stat error masks an existing snapshot as absent, and now surfaces read errors (#911); the opencode adapter surfaces permission errors on a plugin's `commands/`/`agents/` directories instead of silently skipping them (#912)
- Directory and file reads across cache prune/gc, skill validation, bundle rules/content ingestion, opencode plugin MCP/hooks parsing, and settings import now surface permission errors instead of an `exists()` stat masking them as "absent" — closing the last of this class, including a case where an unreadable skills directory silently bypassed skill validation (#915, #916)

## [3.5.1] - 2026-07-15

### Fixed

- `remote_sync` no longer blocks manual `llmenv sync` and `llmenv plugin-sync` commands — it only gates the non-interactive throttled pull during `llmenv export` (#835)

## [3.5.0] - 2026-07-15

### Added

- Configurable session-log retention: `session_log.transcript.retention_days` — best-effort deletion of stale session-log files before each SessionStart; validated >= 1 (#812)
- Add `cache.remote_sync` config option (default `true`) to disable remote git operations — prevents shell freezes when 1Password's SSH agent is locked and an SSH askpass prompt hangs terminal-based git ops (#833)

### Changed

- Build manifest once per export/regenerate instead of once per adapter, reducing repeated work in multi-engine setups (#708)
- Hot-path optimizations for hook-run pipeline: cache Env::detect() results (30s TTL), cache bundle merge by config mtime, reuse Tokio runtime and MCP HTTP client via OnceLock (#813)

### Fixed

- Remove dead process-static CONFIG_CACHE from hook_run that never saved a parse (each hook event is a fresh process); poisoned-cache log no longer fires on cold-start misses (#706)
- Add eprintln! diagnostic when fs::canonicalize() fails in read-once, so operators can detect non-canonicalized cache keys (#728)
- Add eprintln! diagnostic when deprecated PascalCase 'filePath' key is used in read-once, surfacing format drift (#729)
- Preserve MCP server sub-keys (runtime auth tokens) across re-materialization in `merge_mcp_into_claude_json` — fixes silent auth loss on every materialize in Loose/Normal mode (#814)
- Fail fast on manifest build error with preserved error chain instead of silently falling back to stale manifest (#708)
- Gate git marketplace and external plugin sync behind `cache.remote_sync` to prevent hangs when remote sync is disabled
- Distinguish local-only commits from pushed commits — prints "Committed locally (remote sync disabled — push skipped)" instead of misleading "Synced config to GitHub" when remote_sync is off
- Add `## Version X.x` headers to the generated website changelog for correct section hierarchy across major versions

## [3.4.0] - 2026-07-14

This release tightens error diagnostic coverage across two dozen silent-fallthrough
sites, adds PermissionMode variants for granular permission control, hardens cache
GC edge cases, and normalizes JSON/YAML merge null-strip behavior.

### Added

- Add `auto`, `dontAsk`, and `manual` PermissionMode variants alongside
  existing boolean/string forms — `auto` is only honored from user-scope
  settings, `dontAsk` skips the permission prompt, and `manual` matches
  the default deny-mode behavior (#748)
- Migrate ephemeral state (`projects/`) across hash changes in Strict
  mode materialization (#746, #797)

### Fixed

- Fold `strip_json_nulls` into `normalize_json` so every merge path (not just
  `reconcile_settings`) benefits from null-tolerant merge dedup (#718)
- Add null-stripping to `normalize_yaml` and insert-path null guard to
  `merge_yaml` for YAML merge parity with JSON (#718)
- Session log transcript correlation (`session_log::state`) no longer
  silently fails when `state_dir()` is unavailable — falls back to CWD with
  a `tracing::warn!` instead of returning `None`/`Err` (#737)
- Add `tracing::warn!` diagnostics to 7 additional silent-error swallowing
  sites in file_sink, event serialization, read-once canonicalize, throttle
  error body, consolidation error body, and MCP client error body reads (#773)
- Enrich pre-subscriber diagnostics — promote event serialization failures
  to `error!`, add URL context to throttle/consolidation error messages,
  and log fallback path in `state_path()` warnings (#784)
- Surface silent error swallowing in read-once hook — `state_dir()`
  resolution failures are now logged as warnings before returning empty
  strings (#760)
- Surface silent error swallowing in doctor version skew check —
  `read_dir` failures on adapter cache directories are now logged as
  warnings instead of being silently skipped (#764)
- Surface silent error swallowing in login auth status update —
  `CacheManifest::read` failures are now logged as warnings instead of
  being silently skipped (#765)
- Surface silent error swallowing in auth, throttle, hook-run, and
  reconcile_settings — read/parse failures are now logged as warnings instead
  of being silently discarded (#749)
- Fix transcript session id parsing — ICM returns the session id as a JSON
  object, not a bare ULID, so every transcript record call was passing a JSON
  blob instead of a real id and records went nowhere (#755)
- Add diagnostics for walkdir entry errors in scope matcher — I/O errors
  during directory traversal are now logged as warnings instead of silently
  skipped (#752)
- Add diagnostics for project marker file read errors — read failures on
  `.llmenv.yaml` are now logged as warnings before returning defaults (#753)
- Add diagnostics for config-context stdin JSON parse failures — parse
  errors are now logged as warnings before falling back to SessionStart (#754)
- Surface silent error swallowing in settings.json parse — parse failures
  in `apply_seeded_settings` are now logged as warnings instead of silently
  returning defaults (#762)
- Surface silent error swallowing in version comparison — malformed version
  strings in `compare_versions` are now logged as warnings instead of silently
  returning `Equal` (#766)
- Surface silent error swallowing in session log path resolution — path
  resolution failures are now logged to stderr instead of silently falling
  back to CWD before the tracing subscriber is initialized (#763)
- Upgrade `debug_assert!` to `tracing::warn!` in scope matcher — walkdir
  entries outside the workspace root are now surfaced as warnings instead
  of only being checked in debug builds (#761)
- Remove angle brackets from bare URLs in changelog and release docs —
  `<url>` is interpreted as JSX by Docusaurus, breaking the `docs.yml`
  CI build against `website/docs/changelog.md` and `website/docs/release.md`
  (#811)
- GC in Normal mode now age-checks each shape individually instead of
  treating the entire version generation as one unit (#738, #797)
- Clock-skew handling in GC — entries with future mtimes are now
  treated as expired with a logged warning instead of silently skipped
  (#797)
- Edge-case hardening in cache lifecycle — log I/O errors in ephemeral
  migration, attempt older siblings on copy failure, clean up `.tmp`
  staging directories in GC, and log unexpected entries (#797)

## [3.3.0] - 2026-07-13

### Deprecated

- The old boolean `session_log` shape (`file: bool`, `transcript: bool`,
  `verbose: bool`) is deprecated. It still parses in 3.x but will be
  removed in 4.0. Migrate to the new per-sink mapping blocks. ([#744](https://github.com/phaedrus1992/llmenv/issues/744))

### Removed

- Remove dead `diff` field from `ReadOnce` config schema — the
  planned phase-2 delta mode was never implemented (#725)

### Changed

- `session_log.verbose` replaced with per-sink `level` (info/debug/trace).
  `session_log.file` and `session_log.transcript` are now mapping blocks with
  `enabled` + `level` fields. Old boolean shape still parses. ([#740](https://github.com/phaedrus1992/llmenv/issues/740))

### Fixed

- Early-exit hook-run before scope evaluation for events that
  produce no memory actions — saves ~3.5ms per PreToolUse
  dispatch on a loaded config (#702)
- Thread `--engine` flag through to adapter selection so
  hook-runs targeting non-default engines (e.g. opencode)
  actually use the correct adapter instead of always env-sniffing
  (#704)
- Fix WebSearch auto-store labelling "URL: unknown" instead of
  the actual search query — read `tool_input.query` for WebSearch
  and label as `Query:` (#707)
- Strip ICM advisory lines ("Consider saving", "No memories found.")
  from hook-run recall output — ~1KB/turn of noise in agent
  conversations (#692)
- Fix doctor false-flagging marketplaces pinned to annotated
  tags as broken — `git rev-parse <tag>` returns the tag
  object SHA, not the commit SHA; use `^{commit}` peeling for
  commit-vs-commit comparison (#695)
- Fix project-scoped tags from `.llmenv.yaml` leaking into
  host-level plugin collection, MCP server, and throttle
  resolution — introduce `non_project_tags()` to exclude
  project-scoped tags from host config generation (#696)
- opencode adapter not activating when `OPENCODE_CONFIG_DIR` is unset
  (now falls back to checking if `opencode` is on PATH) (#657)
- Fix read-once hook using PascalCase `filePath` when Claude Code
  sends snake_case `file_path` — production read-once was a
  complete no-op against any Read call (#724)
- Move `prune_stale_sessions` from `SessionCache::load()` (runs
  on every Read) to `save()` — eliminates redundant readdir +
  stat per Read call (#726)
- Surface silent error swallowing in config load, session-log
  correlation, and setup detection — add `inspect_err`
  diagnostics before `.ok()`/`.ok()?`/`unwrap_or_default()` that
  silently discarded errors (#731, #710, #712, #713)

### Added

- Add `llmenv upgrade` subcommand for self-upgrade from
  GitHub releases (`--check`, `--track beta|release`,
  `features.upgrade.track` config option) (#686)
- Add model provider configuration
  (`capabilities.model_providers`) with schema types,
  validation, merge rules, and CrushAdapter rendering
  (#526, #527, #528)
- Add default model selection
  (`capabilities.default_models`) for role-keyed model
  resolution across providers (#530)
- Add content-based scope matching with file glob
  patterns (`scope.content`) — auto-activates tags when
  matching files exist in the working directory, without
  requiring `.llmenv.yaml` markers (#278)
- Cache hashing now supports `version: major` granularity — set
  `hashing: { normal: { version: major } }` in config.yaml to key
  cache folders on major version only (e.g. `1/` instead of `1.2/`).
  Default remains `minor` for full backward compatibility. (#651)
- opencode engine support — new `opencode` adapter with full parity
  vs the claude-code adapter: AGENTS.md, rules, skills, MCP
  (local/remote), LSP, permissions, hook bridging via a generated JS
  shim plugin, and Claude-plugin content translation (#656, #657)
- JSON Schema generation for materialized configs — adapters that
  derive `JsonSchema` on their output structs now emit a
  `{adapter}.schema.json` sidecar alongside the native config file,
  enabling IDE validation and editor autocompletion for materialized
  opencode.json files. (#660)
- Add read-once file deduplication hook — tracks files
  read via the Read tool within a session and skips
  re-reading unchanged files within a configurable TTL
  (`features.read_once`). Includes deny-mode envelope to
  block writes to never-read files (#318)
- Add slippage control bundle — effort-level injection
  and compaction-survival rules to improve agent behavior
  consistency across long sessions
  (`features.slippage`) (#317)
- Add TTL-based memory retention pruning
  (`llmenv memory prune`, `memories.retention` config with
  per-type durations, `memories.auto_prune` flag during
  materialize) (#270)
- Add post-session LLM consolidation — after SessionEnd,
  distills recent memories into permanent semantic rules
  via direct Anthropic API call, reducing context drift
  across sessions (#595)

## [3.2.0] - 2026-07-11

### Changed

- Move WebFetch/WebSearch ICM storage and PostSession consolidation to background
  detached child processes, reducing hook latency for common events (#670)
- Cache parsed config by file mtime in hook-run to avoid redundant YAML parsing on each event (#670)

### Added

- `llmenv doctor` checks that config-dependent executables (`icm`,
  `mcp-proxy`/`uvx`, `claude`, `crush`) are available on `PATH`,
  respecting each tool's config conditions (memory entries, disabled
  engines, optional status). (#655)
- Add Discord community link to README and getting-started guide

### Fixed

- `capabilities.permissions` and `native_permissions` rules
  (top-level or bundle-contributed) whose `pattern`/`paths` have
  unbalanced parentheses — e.g. a process-substitution deny pattern like
  `bash <(curl *` — are now rejected at config-load time with a fix hint,
  instead of rendering into a `Tool(pattern)` string that Claude Code/Crush
  silently drop at settings-load time. This previously left `deny` rules
  silently non-functional with no warning from `llmenv doctor` or config
  validation. (#664)
- Validate skill-file paths with CommonMark-aware parsing (`pulldown-cmark`)
  instead of fragile heuristics. Fenced/indented code blocks and inline code
  spans containing `~/.claude` no longer falsely trigger configuration-path
  validation errors. (#659)
- Fix root-level `lsp:` and `skills:` declarations in `config.yaml` not
  being materialized into the rendered manifest. These were parsed,
  validated, and documented but silently never reached the output. (#661)
- Fix false `"marketplace.json broken"` warning from `llmenv doctor` when
  the context-mode marketplace clone is properly synced but lacks a
  standalone `marketplace.json` — the marketplace is managed internally
  and the check was a false positive
- Fix loopback address detection in the ICM MCP SSRF guard to cover the
  full `127.0.0.0/8` range, unspecified addresses (`::`, `::0`, `0.0.0.0`),
  and provide a safer fallback when `needs_proxy` cannot be determined
- Fix background PostSession consolidation child process inheriting stdin,
  which could cause hangs; add trace logging for CONFIG_CACHE poison
  detection

## [3.1.0] - 2026-07-10

### Added

- Auto-activate OS tag in scope resolution — bundles with OS-specific `when:` tags
  (e.g. `linux`, `macos`, `windows`) now activate automatically without requiring
  manual scope configuration (#638)
- Create plugin cache directory automatically on export (`CLAUDE_CODE_PLUGIN_CACHE_DIR`),
  and add `llmenv prune --plugin-cache` flag for explicit shared plugin cache cleanup (#643)

### Fixed

- Build static Linux binaries with musl (`*-linux-musl`) instead of glibc
  (`*-linux-gnu`) so the pre-built Homebrew-tap binaries work on any Linux
  distro regardless of system glibc version (#647)
- Fix typos in `llmenv prune` output text

## [3.0.0] - 2026-07-10

### Major changes since v2.4.1

This release introduces a multi-engine architecture (Crush alongside Claude
Code), a built-in persistent memory system via ICM, automatic context-mode
integration, and a new interactive setup wizard. Full granular changeset in
the rc.1 and rc.2 sections below.

- **Multi-engine support** — llmenv now drives Crush as a second agent engine
  alongside Claude Code. `export`/`hook`/`regenerate` iterate all installed
  adapters. The CrushAdapter renders hooks, MCP servers (stdio/SSE/HTTP), LSP,
  permissions, and skills against Crush's actual schema.
- **ICM Memory System** — Built-in persistent memory with session logging
  (transcript + JSONL file), CLI observability (`llmenv memory stats|list|diff|prune`),
  importance/type annotations, consolidation groundwork, and `SessionStart`/
  `SessionEnd` lifecycle hooks that actually wire memory wake-up and store.
- **Context-mode integration** — Enabling `features.context_mode` auto-wires
  the context-mode plugin: marketplace clone, MCP server, durable data dir,
  and permissions. Supersedes the removed `LLMENV_BASH_BAN`.
- **`llmenv setup` wizard** — Interactive command that scans existing tool
  configs (`~/.claude`, `~/.cursor`), prompts for preferences, and generates a
  validated `config.yaml` with starter `AGENTS.md`.
- **First-class LSP & Skills** — Declare language servers (`name`, `command`,
  `filetypes`, `init_options`, etc.) and skills directly in config or bundles,
  tag-scoped and independent of the plugin model.
- **MCP field parity** — `headers`, `disabled`, `disabled_tools`, and `timeout`
  on MCP server entries.
- **Config validation & observability** — `llmenv doctor` warns on dangling
  bundle dirs, unused marketplace entries, and orphaned `native_permissions`.
  `disabled_engines` skips rendering for named engines. Token-efficiency checks
  in `doctor`, `--compress` export flag.
- **BREAKING:** `session_log` is now a mapping (`{ file, transcript, verbose,
  path, max_content_bytes }`) instead of a path string. The old string form is
  rejected with a migration hint.
- **Removed:** `LLMENV_BASH_BAN` env var; superseded by context-mode.

### Changes since v3.0.0-rc.2

- Forward-merged from 2.4.0: per-hash `CLAUDE_CODE_TMPDIR` temp isolation and
  `CLAUDE_CODE_PLUGIN_CACHE_DIR` durable plugin cache (#630, #632)
- Forward-merged from 2.4.0: `CONTEXT_MODE_DATA_DIR` and other state-directory
  env vars now emit forward-slash paths on all platforms (#497)
- `llmenv doctor` structural validation: dangling bundle directories, unused
  marketplace entries, orphaned `native_permissions` keys (#604)
- CI: trusted publishing to crates.io via OpenID Connect

## [3.0.0-rc.2] - 2026-07-09

### Added

- `llmenv setup` interactive wizard: scans existing tool configurations
  (`~/.claude`, `~/.cursor`), prompts for GitHub repo and bundle organization,
  and generates a validated `config.yaml` with starter `AGENTS.md`. (#561, #575)
- `llmenv setup --rescan`: re-read existing tool configs and refresh the
  enumeration JSON without overwriting config.yaml, AGENTS.md, or bundle
  contents. Composes with `--no-launch` and `--path`. (#576)
- The Claude Code adapter now renders `capabilities.lsp`: entries with an
  `extension_to_language` map (new field, e.g. `{".rs": "rust"}`) render into a
  synthetic skills-directory plugin (`skills/llmenv-lsp/.claude-plugin/plugin.json`),
  which Claude Code auto-loads with no marketplace or install step — its only LSP
  surface is a plugin's `lspServers` manifest key. Entries without the map are
  skipped (with a warning) rather than rendered incorrectly, since the existing
  `filetypes` field (language ids) doesn't reliably convert to Claude's required
  extension-to-language form. (#556)
- `CrushAdapter` hardening: incompatible hook events, `mcp_tool` hooks, and
  non-skill plugin content (`agents/`, `commands/`, `hooks/`) now warn and skip
  instead of hard-erroring the entire render — one unsupported piece no longer
  blocks Crush output altogether. (#543)
- `llmenv doctor` now reports, by name, every hook event that a `PATH`-detected
  adapter can't materialize (e.g. Crush skipping a `PostToolUse` hook), and its
  token-efficiency checks now count a var as set if it's declared in
  `native.claude_code.env`, not only in the live process environment. (#543)
- Top-level `disabled_engines` config list: skip rendering for named engines
  (e.g. `claude_code`, `crush`) even when their binary is on `PATH`. An entry
  that doesn't match any registered engine prints a warning on every
  `export`/`regenerate`/`doctor` run (not just `llmenv validate`). Matching is
  case-insensitive, so `Claude_Code` or `CRUSH` disable the same engines as
  their lowercase form, and the `--engine` flag's own unknown-engine check
  now matches case-insensitively too. (#562, #564)
- Add optional `<!-- llmenv-type: episodic|semantic|procedural -->` HTML-comment marker in
  context chunks to classify stored memories by type. Types persist as ICM memory metadata and
  can be filtered in recall. Configurable default via `default_type` on memory server entries. (#267)
- Add `llmenv memory stats|list|diff|prune` CLI subcommand for ICM store observability. `stats`
  shows record counts, `list` dumps memories for the active scope, `diff` highlights changes
  since the last session snapshot. (#268)
- Add optional `<!-- llmenv-importance: low|medium|high|critical -->` marker to tag memory
  importance at write time. Configurable per-type defaults via `type_importance` map on memory
  server entries. SessionEnd writes now skip duplicate chunks when unchanged. (#269)
- Add `consolidation` config section with `enabled` and `max_rules_per_session` fields.
  Wires a diagnostic consolidation hook into the SessionEnd lifecycle; LLM integration
  deferred. (#271, #595)
- Add three structural validation checks to `llmenv doctor`: warn on dangling bundle
  directories (declared but missing on disk), unused marketplace entries (defined but
  unreferenced), and orphaned `native_permissions` keys (no matching MCP server or
  engine adapter) (#604)

### Changed

- Replace stale Claude Code env var table in `docs/env-vars.md` with a link to the
  [upstream docs](https://code.claude.com/docs/en/env-vars)

### Fixed

- Fix `export`/`regenerate` never actually materializing Crush output: the internal
  materialization step ignored which adapter was passed in and always rendered Claude
  Code's layout, so `crush.json` and `CRUSH_GLOBAL_CONFIG`/`CRUSH_GLOBAL_DATA` were never
  produced even with `crush` on `PATH`. `regenerate` also gained the same per-adapter
  `PATH`-gated loop `export` already had. (#543)
- Fix `CrushAdapter` hard-erroring the *entire* render over a single incompatible hook
  event, `mcp_tool` hook, or plugin with `agents/`/`commands/`/`hooks/` content — one
  unsupported bundle previously blocked Crush output altogether. Incompatible pieces
  are now skipped with a warning naming them; everything Crush can support still
  materializes. (#543)
- Fix `LLMENV_STATE_DIR` (and other configured tool-state relocation vars) getting
  silently overwritten with the wrong adapter's state directory once more than one
  adapter materializes in the same `export`/`regenerate` run — the durable-state
  feature is scoped to tools writing into `CLAUDE_CONFIG_DIR`, so it now only runs
  for the Claude Code adapter instead of once per adapter. (#543)
- Fix unbounded, non-timeout-bounded DNS resolution in the ICM MCP client's SSRF
  guard: `validate_url_production` resolved domain hosts via a plain blocking
  `to_socket_addrs()` call before the 2s `HOOK_TIMEOUT` was ever applied, so a slow
  or failing DNS resolver could hang `llmenv hook-run` — including the per-prompt
  `turn_start` hook — for minutes instead of seconds. Resolution is now bounded by
  the same timeout via a dedicated helper. (#547)
- Fix `CrushAdapter` exporting `CRUSH_GLOBAL_CONFIG` pointing directly at the rendered
  `crush.json` file instead of the directory containing it. Crush's own config loader
  joins `crush.json` onto `CRUSH_GLOBAL_CONFIG` itself, so the file-path value made it
  look for `crush.json/crush.json` and fail to load — `crush` couldn't start with any
  llmenv-managed config. `CRUSH_GLOBAL_CONFIG` now points at the cache directory, matching
  the original design intent. (#551)
- Fix `CrushAdapter` rendering hooks in Claude Code's nested `{matcher, hooks:
  [{type, command, tool}]}` shape instead of Crush's flat `HookConfig` (`{matcher?,
  command}`) — Crush read an empty `command` off the wrapper object and rejected the
  whole config with `hook PreToolUse[0]: command is required`, so no hook (or any
  other capability sharing the render) ever reached Crush. Also ports Claude Code's
  bundle-relative hook-script path resolution (a bare `hooks/foo.sh` in a hook
  `command` resolves against the bundle's directory) into the shared adapter helper
  so Crush benefits from it too — it previously only ran for Claude Code, leaving a
  bundle-authored relative script path broken under Crush. (#551)
- Fix `CrushAdapter` rendering MCP servers, LSP `init_options`, and permissions in
  Claude Code's shapes instead of Crush's actual schema
  ([crush.json schema](https://charm.land/crush.json)), found by auditing the adapter against it: every
  MCP server previously failed to initialize because Crush's required `type` field
  (`stdio`/`sse`/`http`) was either missing (stdio entries) or set to the
  nonexistent value `"remote"` (remote entries) — Crush's MCP client hits an
  `unsupported mcp type` error for anything else. LSP `init_options` was written
  under Claude Code's `initializationOptions` key, so Crush's plain
  `json.Unmarshal` silently dropped it. `permissions.denied_tools`/`default_mode`
  were also dropped — Crush's `PermissionsConfig` has only `allowed_tools`; not a
  security regression (Crush already denies-by-default outside the allow-list),
  but dead output. The full rendered config (all three MCP transports, hooks, LSP,
  permissions) now validates against the real schema with zero violations. (#554)
- Fix the ICM memory backend (`session_start`/`turn_start`/`session_end`) being
  completely non-functional whenever it resolved to loopback or a private-network
  address — the documented common topology (AGENTS.md: "the resolved icm MCP
  endpoint can be a remote `icm serve`"). Four bugs stacked, each masking the next:
  the SSRF guard rejected loopback/private/ULA outright (now split into
  `SsrfPolicy::PublicOnly` vs. `AllowPrivateNetwork`, the latter used by the ICM
  client); the client never sent the `Accept` header MCP's Streamable HTTP
  transport requires (406); the client never performed the MCP `initialize`
  session handshake the transport requires (400 missing session ID); and the
  `SessionEnd` store action never sent the tool's required `topic` field. All four
  fixed together; verified end-to-end against a live ICM server. (#548)
- Fix remaining hardcoded ClaudeCodeAdapter call sites: thread the actual adapter identity through
  `build_and_materialize`, `run_export`, `run_regenerate`, `run_prune`, `run_doctor`,
  `run_throttle_inner`, and `hook_run` instead of assuming Claude Code (#544)
- Fix skill materialization rejecting a `SKILL.md` whose `description` contains a colon (e.g.
  "Triggers on: ..."); `name`/`description` values are now auto-quoted before the strict YAML
  parse so a single malformed-looking skill no longer takes down the whole adapter (#568)
- Fix bundle hook paths in generated `settings.json` referencing the source directory instead
  of the materialized cache directory. Hook paths now resolve against the cache copy via
  two-pass resolution — direct join for clean relative paths, suffix-match against the
  materialized manifest for shell-variable/absolute prefixes — with longest-suffix matching
  and path-boundary checks to prevent ambiguous matches. (#162)
- Fix memory deduplication snapshot being written before the MCP store call completed.
  A transient store failure left the snapshot ahead of reality, causing the next
  `SessionEnd` to skip the store and permanently lose the memory chunk.
- Fix unknown keys under `features:` silently degrading instead of producing a clear
  error; `Features` now rejects unknown fields at parse time. (#602)
- Fix skills with the same name from different bundles colliding in materialization
  after tag filtering; skills are now deduplicated by name, keeping the first
  occurrence. (#600)
- Fix `llmenv doctor` not verifying the context-mode marketplace clone exists when
  `features.context_mode.enabled` is true; now warns if the marketplace hasn't been
  synced yet. (#601)
- Fix example bundle hook matchers using glob patterns (`*.rs`, `*.py`, `*.ps1`)
  instead of valid tool-name regexes; corrected to `^(Edit|Write|MultiEdit)$`. (#605)
- Fix example bundle commands containing unsubstituted template placeholders and
  incorrect ICM CLI usage instead of ICM MCP calls. (#606)
- Fix example `fyi` app: race-condition in `mkdir` lock in `refresh.sh`, missing
  `TypeError` in toggle handler, missing `Origin` check on POST endpoints, and
  phantom `topFocus` in `SPEC.md`. (#607)
- Fix example plugin augmentation: pinned slop-scan wrapper and cryptic dangling
  bullet in `general.md`. (#608)

## [3.0.0-rc.1] - 2026-07-01

### Added

- `features.context_mode` built-in feature: enabling `features.context_mode.enabled`
  auto-wires the context-mode plugin (marketplace, plugin, durable
  `CONTEXT_MODE_DATA_DIR`, and MCP permission) — the token-efficiency counterpart
  to the built-in ICM memory feature. Warns when the plugin is also declared manually
  in a plugin-collection. (#490)
- ICM-transcript session logging: llmenv records scope + lifecycle (and, with
  `session_log.verbose`, prompts and tool use) into ICM's transcript store via
  the ICM MCP, discoverable by `llmenv-tag:` / `llmenv-bundle:` tokens and
  project. A local JSONL `file` sink mirrors the same stream, independent of
  ICM reachability. (#382)
- The Claude Code adapter now auto-registers `SessionStart`/`SessionEnd` hooks
  running `llmenv hook-run`, fixing a gap where the ICM memory wake-up/store
  dispatcher existed but was never wired into generated `settings.json` —
  memory wake-up/store now actually fires. Continuous per-prompt recall
  (`turn_start`) is still unwired; tracked in #499. (#382)
- Multi-engine foundation for a second agent engine (Crush): `export`, `hook`,
  and `regenerate` now iterate a registry of engine adapters, materializing each
  into its own per-engine cache subtree and skipping any whose binary isn't on
  `PATH`. Claude-only users see no behavior change. Groundwork for the Crush
  adapter (#506); no Crush support ships yet. (#502)
- Add first-class `lsp:` capability: declare language servers (`name`, `when`,
  `command`, `args`, `env`, `disabled`, `filetypes`, `root_markers`,
  `init_options`, `timeout`) at the top level or inside a bundle, tag-scoped like
  `mcp`. Engines with no LSP concept (Claude Code) silently ignore them. (#503)
- Add first-class `skills:` capability, decoupled from plugins: declare a skill
  (`name`, `path`, `when`) directly in config or a bundle, tag-scoped, validated
  with the same frontmatter and path checks as plugin-bundled skills. (#504)
- Add MCP server field parity: `headers`, `disabled`, `disabled_tools`, and
  `timeout` on MCP server entries. All optional — existing configs parse
  unchanged. (#505)
- `CrushAdapter`: Crush is now a supported engine. `export`/`hook`/`regenerate`
  render `crush.json` when `crush` is on `PATH`. What maps: permissions →
  `allowed_tools`/`denied_tools` (lossy, fail-closed — `ask` rules collapse to
  `denied_tools`, never silently allowed; Crush has no ask concept); hooks →
  `PreToolUse` only (`mcp_tool`-kind hooks and unsupported hook events hard-error
  with an actionable message); MCP servers (including `headers`, `disabled_tools`,
  `timeout`); LSP servers → `lsp.<name>`; first-class skills and plugin-projected
  skills → `options.skills_paths`. Non-skill plugin content (`agents/`, `commands/`)
  hard-errors naming the offending plugin. `native.crush` / `native_permissions.crush`
  / `native_hooks.crush` / `native_mcp.crush` merge verbatim — provider/model config
  lives here until first-class provider config ships (#508). Docs in #507. (#506)

### Changed

- **Behavior change (dual-engine export):** `export`, `hook`, and `regenerate`
  now iterate all registered engine adapters. If `crush` is on `PATH`, a new
  `crush/` cache subtree is materialized and `CRUSH_GLOBAL_CONFIG` /
  `CRUSH_GLOBAL_DATA` are exported alongside the existing Claude Code env vars.
  Claude-only users (no `crush` binary on PATH) see no change. (#502, #506)
- **BREAKING:** `session_log` is now a mapping (`{ file, transcript, verbose,
  path, max_content_bytes }`), not a path string. ICM transcript logging is on
  by default. The pre-3.0 `session_log: "<path>"` form is rejected with a
  migration hint. (#382)

### Removed

- `LLMENV_BASH_BAN` env var and its deny-rule wiring. It was broken as shipped
  (read from llmenv's process env before bundle-declared values landed) and is
  superseded by the built-in context-mode feature. (#490, removes #464)

### Fixed

- Fix marketplace and plugin-payload sync returning a broken clone with unstable cache key when
  git HEAD cannot be resolved. Now detects and errors on broken clones (after clone or pull),
  cleans up the corrupted directory, and forces a fresh clone on retry (#537)

## Version 2.x

## [2.4.1] - 2026-07-10

- CI updates to support trusted publishing to crates.io

## [2.4.0] - 2026-07-10

### Added

- Add per-hash temp directory isolation for Claude Code subprocesses: `CLAUDE_CODE_TMPDIR`,
  `TMPDIR`, `TMP`, and `TEMP` env vars now point to `<cache_dir>/<hash>/tmp/`, scoping
  temporary files to the current content hash (#630)
- Add durable plugin cache directory: `CLAUDE_CODE_PLUGIN_CACHE_DIR` now points to
  `<state_dir>/plugins/` so plugins are not re-downloaded on every scope change (#632)

### Fixed

- Fix hook context emission including `additionalContext` content in store-only events
  (SessionStart, SessionEnd), which Claude Code's hook schema rejects — store-only events now
  emit empty output instead of triggering a validation error at the end of every session (#558)
- Fix `CONTEXT_MODE_DATA_DIR` and other state-directory env vars (from
  `materialize::state::state_env_vars`) emitting platform-native path separators
  (`\` on Windows) instead of forward slashes, breaking cross-platform compatibility
  for consumers that parse paths in these env vars. Normalization consolidated into
  the existing `normalize_rel` helper. (#497)

## [2.3.0] - 2026-06-30

### Added

- Add `features.throttle`: keep an LLM backend within its rate limits by polling usage and
  inserting a capped, adaptive delay as the request budget runs low, instead of hitting a hard
  429. Tag-scoped like `features.memory`; currently supports the `umans` backend (#487)

## [2.2.1] - 2026-06-24

### Fixed

- Fix `llmenv export` aborting with "variable value contains forbidden control character" for
  `LLMENV_ICM_CONTEXT` and other legitimately multiline values; value validation now rejects only
  NUL, since every emission path single-quotes the value and newlines are inert there (#469)

## [2.2.0] - 2026-06-23

### Added

- Add built-in `token-efficiency` example bundle with env vars (`LLMENV_BASH_BAN`, `CBM_WARN_THRESHOLD`,
  `CBM_AUTOINDEX`), SessionEnd auto-handoff hook, SessionStart context-mode reminder hook,
  PostToolUse reject-scanner scaffold, and minimal `native_permissions` limiting Bash to
  state-mutation operations (git, mkdir, curl, trash). Include per-stack rule files (`bash.md`,
  `rust.md`, `typescript.md`, `skill-gates.md`) documenting the skill-gate pattern for conditional
  skill activation by language tag, prerequisite, or indexed content (#218, #219, #220, #222, #223)
- Add `--compress` flag to `llmenv export`: strips trailing whitespace and collapses excessive blank
  lines for token-efficient AGENTS.md output (#226)
- Wire `LLMENV_BASH_BAN` env var into the Claude Code adapter permission layer: when set, denies
  Bash tool invocations whose commands match any comma-separated prefix pattern before execution
  (#464)

### Fixed

- Fix `token-efficiency` example bundle declaring `BASH_BAN` instead of `LLMENV_BASH_BAN`; the
  Bash deny feature silently failed for any user of the example config (#466)
- Fix `token-efficiency` example bundle placing env vars under `features.env` instead of the
  top-level `env` key and using snake_case hook event names instead of PascalCase (e.g.
  `session_end` → `SessionEnd`); env vars were not exported and hooks never fired
- Fix `LLMENV_BASH_BAN` accepting patterns containing `)`, `(`, and newlines that produced
  malformed deny rules; invalid pattern characters are now rejected at startup (#465)
- Fix `LLMENV_BASH_BAN` treating a non-unicode env var value the same as the variable being
  unset; non-unicode values now return an error instead of silently disabling enforcement (#465)
- Fix `llmenv export --compress` not preserving the final newline, producing non-POSIX output
  (#465)


## [2.1.0] - 2026-06-23

### Added

- Add `session_log` config field: opt-in JSONL tracing of all llmenv log events to
  a file for diagnosing hooks and materialization without reading stderr (#382)
- Add SSH auth negotiation timeout (`ssh -o ConnectTimeout`) and HTTP pack-transfer
  stall detection (`http.lowSpeedTime`/`http.lowSpeedLimit`) to all git subprocesses,
  preventing indefinite hangs on slow or unresponsive servers (#453)
- Add annotated `examples/my-llmenv/` reference config: a fully commented example
  covering `config.yaml`, five bundles, hooks, skills, rules, and scripts
- Detect volta, fnm, Linux pnpm (`~/.local/share/pnpm/`), and macOS pnpm
  (`~/Library/pnpm/`) install paths when seeding `installMethod` in Claude Code
  settings; previously these were classified as `native`

### Fixed

- Fix `GIT_SSH_COMMAND` being overwritten by llmenv's SSH timeout injection;
  user SSH identity files, `ProxyJump`, and other existing SSH customizations
  are now preserved
- Fix `seed_install_method` overwriting a user-customized `installMethod` value
  in Claude Code `settings.json`; the field is now only written when absent
- Fix `seed_install_method` silently swallowing I/O errors (e.g. permission
  denied) when reading `settings.json`; non-NotFound errors now propagate
- Fix long interactive session pause when GitHub remote is unreachable: all git
  subprocesses now apply a TCP connection timeout (`GIT_CONNECT_TIMEOUT` — 10 s
  for background fetch/pull, 30 s for explicit plugin clone/fetch)
- Fix malformed `marketplace.json` entries (missing or invalid `source` field)
  being silently dropped; these now emit a `warn` log with the entry details (#361)

### Security

- Reject NUL, newline, and carriage-return characters in env var values at config
  load time; these were previously accepted silently and could interfere with shell
  export (#356)
- Reject `file://` transport in external plugin source URLs; only `https://` and
  SSH remotes are permitted (#360)
- Remove `StrictHostKeyChecking=accept-new` from llmenv's SSH options for git
  operations; this option weakened host-key verification (MITM/DNS-hijacking
  exposure) and was unrelated to the timeout feature it was grouped with


## [2.0.5] - 2026-06-18

### Added

- Fold six `*-ls` listing commands into `status` subcommands: `status bundles`,
  `status tags`, `status scopes`, `status mcps`, `status marketplaces`,
  `status plugins`. The top-level `*-ls` forms are retained as hidden deprecated
  shims and will be removed in 2.1.
- Add `context --bundle <name>` to narrow the context view to a single bundle,
  showing its env vars, hooks, MCPs, plugins, and skills
- Add `context --why` to show activation tracing — which scope triggered each
  active tag and which tags fired each bundle
- Add `export --explain` to annotate each exported variable with its source
  (adapter or llmenv introspection)
- Add `sync --dry-run` to preview pending config changes without committing
- Add `check-stale --auto-fix` to automatically re-materialize config on drift
  rather than only printing a warning
- Add `validate` command to check config for structural issues (duplicate bundle
  names, bundles with no activation tags)
- Add `edit [bundle-name]` command to open `config.yaml` or a named bundle file
  directly in `$EDITOR`
- Add `completions <shell>` command to generate shell completion scripts for
  bash, zsh, and fish
- Document `regenerate`, `login`, `config-context`, and `config-guard` commands
  in `commands.md`; add `regenerate` and `login` to the `getting-started.md`
  quick-reference table
- Expand `doctor` entry in `commands.md` to list the token-efficiency settings
  it checks

### Fixed

- Fix `edit` command allowing paths outside the config root via `..` traversal;
  the target path is now canonicalized and validated before opening
- Fix `edit` command ignoring arguments in `$EDITOR` (e.g. `code --wait`);
  the editor value is now split on whitespace before invoking
- Fix `validate` not checking `enable_bundles` references in project-scoped
  config; unknown bundle names now report an error regardless of scope type
- Fix `plugin-sync` silently succeeding when a configured plugin is absent from
  the marketplace manifest after sync; it now prints a user-visible error and
  exits non-zero
- Fix `status` listing commands and `doctor --all` incorrectly classifying MCPs,
  bundles, and plugins as orphaned when their `when:` tags are emitted only by
  project scopes; the emitted-tag set now includes project-scope active tags

## [2.0.4] - 2026-06-16

### Added

- Provide prebuilt `linux/aarch64` (ARM64) release binaries

### Fixed

- Fix `hookEventName` being emitted at the top level of hook JSON instead of
  inside `hookSpecificOutput`; it is now nested per the Claude Code hook schema,
  so hooks that read the event name from context find it in the right place (#419)
- Fix `llmenv plugin-sync` silently dropping all externally-sourced plugins
  (e.g. `slack`, `superpowers`) whose `marketplace.json` entry uses the
  `{"source": "git", "url": "..."}` object form; only bare-string sources were
  parsed, so every object-form entry was lost. Malformed object-form entries now
  emit a warning, and the related messages correctly direct users to
  `llmenv plugin-sync` instead of `llmenv sync`
- Fix hooks crashing with a broken-pipe error when the agent truncates their
  stdout early; hooks are fail-soft and now exit 0 on `SIGPIPE` (#422)
- Fix bundle and tag memory recall errors being silently discarded; all MCP
  action failures (recall, tag recall, bundle recall, store) now emit a
  `tracing::warn!` with structured context so misconfigured or unreachable
  recall is diagnosable without source-level debugging (#421)

## [2.0.3] - 2026-06-15

### Fixed

- Fix `SessionStart` (and other hook) output missing the required `hookEventName` field,
  causing Claude Code to reject hook JSON with "hookSpecificOutput is missing required
  field 'hookEventName'" on startup

## [2.0.2] - 2026-06-14

### Fixed

- Fix `cargo release --workspace` not bumping sub-crates: add explicit
  `shared-version = true` to each sub-crate `release.toml` so cargo-release
  treats them as part of the workspace version group
- Fix CI publish step silently timing out when sub-crate versions don't match
  the release tag: add upfront version validation that fails fast with a clear
  error message
- Fix `pre-release-hook = []` panic in cargo-release 1.1.2: remove empty hook
  arrays from sub-crate configs and update workspace hook to use `${WORKSPACE_ROOT}`
  so it resolves correctly from any sub-crate working directory

## [2.0.1] - 2026-06-14

### Fixed

- Fix multi-crate crates.io publishing: enable sub-crates (`llmenv-util`, `llmenv-paths`,
  `llmenv-git`, `llmenv-config`) for publishing with required metadata, bump all to 2.0.0
  to match root, and publish in dependency order with crates.io indexing polls in CI

## [2.0.0] - 2026-06-14

### Added

- Add token-efficiency checks to `llmenv doctor`: warns when
  `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE`, `BASH_MAX_OUTPUT_LENGTH`, `MAX_MCP_OUTPUT_TOKENS`,
  or `ENABLE_PROMPT_CACHING_1H` are not set (or misconfigured); informs when
  `CLAUDE_CODE_SUBAGENT_MODEL` is unset; warns when no `context-mode` MCP server is
  configured
- Add `config::template::generate_template()` function; `llmenv init` now derives the
  config template from a single source rather than a hardcoded string, making it easier
  to keep the template in sync as the schema evolves
- Add `llmenv config-context` subcommand, auto-registered as a `SessionStart` hook
  by the Claude Code adapter; emits source config file and bundles directory paths
  as `hookSpecificOutput.additionalContext` so the agent always knows where to edit
  llmenv config rather than touching managed cache files
- Add `llmenv config-guard` subcommand, auto-registered as a `PreToolUse` hook
  (matcher: `Write`, `Edit`, `MultiEdit`) by the Claude Code adapter; warns when the
  agent writes to a path inside the managed cache directory and redirects to the
  source config; always exits 0 (fail-soft, never blocks the write)
- Add stable authentication cache: `oauthAccount` credentials are now stored in
  `state/auth/<uuid>.json` outside the content-hashed config dir and automatically
  re-injected on every new materialization; Claude Code no longer requires
  re-authentication after a version bump, project switch, or directory change (#172)
- Add `llmenv login [--global]` subcommand: captures credentials via `claude auth login`,
  saves them to the stable auth cache, and optionally persists them globally (#172)
- Add `init.seeded_settings` to `config.yaml`: user-selected keys from
  `~/.claude/settings.json` are seeded into `settings.json` on first materialization of
  a new config folder, carrying over preferences without overwriting managed settings;
  `llmenv init` now prompts to log in, import from `~/.claude`, or skip (#172)
- Add per-bundle `features.memory` overrides: bundles can declare a `features:` block in
  `bundle.yaml` to use a different memory daemon `server_host` per scope, enabling
  different daemons on different machines or networks without a global config change (#335)

### Changed

- Replace ASCII pipeline and precedence diagrams in the concepts and philosophy
  documentation pages with Mermaid flowcharts; the diagrams now render as proper
  graphs on the Docusaurus docs site

### Removed

- **Breaking:** Remove `env` (and its deprecated alias `vars`) from the top-level
  `bundle:` config field. Bundle-level environment variables must now be declared
  in `bundle.yaml` under `capabilities.env`. (#352)

### Fixed

- Fix `config-guard` path-prefix check accepting `..`-based traversal paths (e.g.
  `~/.cache/llmenv/../../../etc/shadow` matched as inside the cache); paths are now
  normalized lexically before the prefix check
- Fix `config-guard` silently swallowing JSON parse failures when the hook payload was
  malformed; non-empty non-JSON stdin now logs a warning to stderr
- Fix `config-guard` not logging when `CLAUDE_CONFIG_DIR` is set but has no recognizable
  `claude-code` ancestor directory; the fallback is now visible to operators
- Fix `config-context` silently substituting a wrong default path when config path
  resolution fails; it now emits a warning to stderr and returns a degraded-state context
  message rather than feeding the agent incorrect file paths
- Fix missing bundle directories being silently ignored; `llmenv` now logs a warning
  when a configured bundle name has no corresponding directory, making typos and
  deleted directories detectable
- Fix `mcp[].env` keys not being validated for the `LLMENV_` prefix or reserved state
  vars (`CLAUDE_CONFIG_DIR`, `LLMENV_STATE_DIR`); these were accepted silently where
  `capabilities.env` already rejected them, creating an inconsistent validation gap
- Fix git fetch spawn errors logged at `debug` level in the background sync path;
  a spawn error (git binary missing or misconfigured) is unexpected and is now logged
  at `warn` so operators can see it
- Fix git reset errors during explicit plugin sync silently logged at `debug` level;
  errors are now logged at `warn` so sync failures surface in production logs (#376)
- Fix clock skew silently bypassing the pull throttle check; when the stored sync
  timestamp is in the future, `llmenv` now logs a `warn` with the skew magnitude
  (`skew_secs`) and proceeds with the pull rather than silently skipping it (#377)
- Fix missing `plugin.json` after a plugin sync being silently ignored; `llmenv` now
  logs a `warn` when the plugin manifest is absent after materializing the plugin,
  making broken plugin installs diagnosable (#379)

## Version 1.x

## [1.0.10] - 2026-06-11

### Added

- `llmenv plugin-sync` now fetches externally-sourced plugins — those whose
  `source` in `marketplace.json` is a git URL rather than a relative path
  within the marketplace clone. Payloads are cloned to a stable path outside
  the hash-keyed config dir so they survive config changes without requiring
  a manual `/plugin install` or re-authentication (#353)

### Fixed

- Fix `env:` declared in a bundle's `bundle.yaml` being silently dropped;
  bundle-level env vars are now merged and exported alongside `Bundle.vars`
  (#351)
- Reject reserved env var names (`CLAUDE_CONFIG_DIR`, `LLMENV_STATE_DIR`) and
  the `LLMENV_*` prefix in `capabilities.env` at validation time; silently
  setting these would shadow adapter-emitted vars and produce conflicts that
  are impossible to diagnose at runtime (#354)
- Detect same-precedence conflicts in `capabilities.env` key merging and error
  with the contributor names and values, matching the existing `default_mode`
  conflict behaviour; previously one of the conflicting values would silently
  win (#355)

## [1.0.9] - 2026-06-10

### Fixed

- Fix `memory.listen_host` unspecified-address warning emitting on every shell
  prompt; the warning now only appears when the ICM proxy actually starts or
  restarts (#347)

## [1.0.8] - 2026-06-09

### Added

- Memory server now supports a `listen_host` option under `features.memory`
  (default `"127.0.0.1"`). Set to `"0.0.0.0"` to accept connections on all
  interfaces, or to a specific IP to bind to one interface. Fixes #337.

### Fixed

- Fix shell hook functions (`__llmenv_precmd`, `__llmenv_prompt`) triggering a
  full environment render inside non-interactive subshells (e.g. Claude Code's
  Bash tool); add early-return guards for both `$-` interactivity and
  `$LLMENV_STATE_DIR` already-active checks (#338)
- Fix empty directories left in rendered output when a bundle contributes no
  files to a subdirectory; `create_dir_all` is now followed by a bottom-up
  prune pass that removes empty dirs without touching the output root (#336)

## [1.0.7] - 2026-06-05

### Added

- Add `mcp:` support in `bundle.yaml`; declare MCP servers inside a bundle using
  the same format as `config.yaml`; tagless entries are active whenever the bundle
  is selected, tagged entries are further filtered by active scope tags (#329)
- `llmenv init` now generates a `README.md` orientation file in the config
  directory on first run; the write is skipped if a `README.md` already exists
  (#325)

### Fixed

- Fix bundle `mcp:` entries accepting names with characters outside
  `[a-zA-Z0-9_-]`; invalid names are now rejected with a clear error (#329)
- Fix missing collision detection between `config.mcp` and bundle `mcp:` entries;
  a name declared in both sources now errors at startup instead of silently
  producing duplicate servers (#329)
- Fix `mcp-ls` omitting bundle-declared MCP servers; bundle MCPs are now listed
  with a `(bundle)` annotation and correct active/orphan status (#329)
- Fix bundle `mcp:` entries accepting the reserved name `icm`; the guard now
  matches the one already present for top-level `config.mcp` (#329)
- Fix `llmenv init` emitting a config.yaml template with a nested `transport:`
  block for MCP servers; the correct flat schema (`type`/`command`/`args` at the
  top level) is now emitted (#325)
- Fix `llmenv init` silently replacing non-UTF-8 path bytes with `?`; non-UTF-8
  paths now fail with a clear error (#325)

## [1.0.6] - 2026-06-05

### Added

- Add `effort_level` and `advisor_size` as first-class capability fields; rendered
  into `settings.json` as `effortLevel` and `advisorSize` for engine adapters to
  consume (`advisor_size` uses generic sizes `"small"`, `"medium"`, `"large"` so
  adapters map to engine-specific models via `native` overrides)
- Add `env` field to `NetworkScope`, `HostScope`, and `UserScope`; environment
  variables declared on a scope are injected when that scope matches, extending
  the existing bundle-level env-var pattern to all scope types
- Add GitHub Actions workflow to auto-close issues when PRs merge to `release/*`
  branches; GitHub's native auto-close only works on the default branch, so this
  workflow parses merged PR bodies for closing keywords and closes referenced
  issues via the API
- Add GitHub Actions workflow to forward-merge `release/*` branches through the
  release chain into `main`; a fix pushed to an older release line cascades
  forward through newer lines automatically, opening a labeled PR (and halting)
  on the first conflict or protected branch instead of being dropped

### Changed

- Rename `bundle.vars` to `bundle.env`; the old key `vars` is still accepted as
  a backward-compatible alias so existing configs continue to work

### Fixed

- Fix `mcp-proxy` spawned during `llmenv export` inheriting the calling shell's
  stdio; when the export was sourced over SSH via `source <(llmenv export)` the
  proxy wrote its logs into the process-substitution pipe, flooding the terminal
  with `command not found: INFO:` lines. The proxy now redirects stdio to
  `/dev/null` and starts in its own process group so terminal job-control
  signals no longer reach it
- Fix `llmenv sync` silently reporting success when `git push` failed; a
  rejected or failed push is now surfaced as an error with git's own message
- Fix git operations potentially hanging on a credential prompt when run with a
  non-interactive stdin (CI, or a sourced `llmenv export`); all git subprocesses
  now detach stdin so they fail fast instead of blocking
- Fix materialized skills failing silently when they referenced bundled scripts
  via hardcoded `~/.claude` paths; such paths resolve against the default config
  dir, not the materialized folder llmenv actually boots. Materialization now
  rejects skills (and rules/CLAUDE.md) carrying `~/.claude` or `$HOME/.claude`
  paths, naming the offending file
- Fix marketplace `git clone`/`fetch` failures hiding git's diagnostic output;
  the underlying stderr is now surfaced (auth failure, bad URL, disk full are
  distinguishable) with any embedded credentials scrubbed from the message
- Fix `llmenv` config auto-pull silently swallowing a failed fast-forward
  (diverged history, conflict, network); a one-line nudge now points at
  `llmenv sync` instead of failing invisibly on every shell prompt

## [1.0.5] - 2026-06-03

### Changed

- GitHub release notes now include inline SHA256 checksums and the changelog
  section for the released version; checksums no longer require downloading a
  separate `checksums.txt` attachment to verify

### Fixed

- Fix documentation referencing `mcp.json` for MCP server configuration;
  servers have been written to `mcpServers` in `.claude.json` since v1.0.0
- Fix `state:` key and `features.memory:` subsection missing from
  configuration reference
- Fix `hook-run` command and command aliases (`scopes`, `tags`, `bundles`,
  `mcps`, `marketplaces`, `plugins`) missing from commands reference
- Add SLSA provenance verification instructions to release documentation;
  SLSA artifacts have been published since v1.0.0 but were undocumented

## [1.0.4] - 2026-06-03

Aborted release. CI pipeline issue.

## [1.0.3] - 2026-06-03

### Fixed

- Fix `reconcile_settings` silently dropping native passthrough keys (e.g.
  `statusLine`, `cleanupPeriodDays`) on re-renders when `settings.json` already
  exists; non-owned keys from `fresh` are now written through on every render

## [1.0.2] - 2026-06-02

### Fixed

- Fix marketplace sync failure silently dropping `CLAUDE_CONFIG_DIR` on export;
  missing local clone now warns and continues rather than propagating an error
  that exited 0 without emitting the env var (#281)
- Fix `run_export` allowing `build_and_materialize` failures to exit 0 without
  emitting `CLAUDE_CONFIG_DIR`; build failures now exit non-zero (#281)
- Fix materialize creating empty cache directories when source bundles are
  deleted or moved (#285)
- Fix `doctor` falsely reporting marker-enabled bundles (e.g. `rust-dev`,
  `python-dev`) as orphans when no project marker is currently active (#284)
- Fix `doctor` suppressing legitimate orphan warnings due to overly-broad
  marker-driven heuristics matching non-marker bundles and tags
- Add remediation hint (`llmenv plugin-sync`) to marketplace unavailability
  warning during export

## [1.0.1] - 2026-06-02

### Added

- Add changelog to Docusaurus documentation site (#258)

### Fixed

- Fix documentation links in README; correct missing `/docs/` path segment in
  several links (#265, #266)

## [1.0.0] - 2026-06-01

### Added

- Add `llmenv doctor` diagnostic command with config, cache, and git health
  checks; `--gc` flag for garbage collection; `cache_retention_hours` setting
  (default 168 hours)
- Add `llmenv prune` command with `--all`, `--older-than <duration>`, and
  `--dry-run` flags; symlink-safe deletion, orphaned `*.tmp` staging dirs always
  cleared (#63)
- Add `llmenv sync` command for on-demand configuration synchronization with
  configurable sync interval
- Add `hook-run` command for engine-neutral lifecycle event dispatching
  (`session_start`, `turn_start`, `session_end`); hooks degrade gracefully on
  failure so they never block the agent (#171)
- Add ICM-aware Claude Code adapter: auto-merges MCP servers into `.claude.json`,
  suppresses native auto-memory when ICM is active, and registers
  `check-stale` `SessionStart` hook for drift detection (#121, #122, #123, #124)
- Add per-feature `native` override maps (`native_permissions`, `native_hooks`,
  `native_plugins`, `native_mcp`) for engine-specific config passthrough; catch-all
  `native.<engine>` block for unmodeled keys; modeled-feature keys in the catch-all
  are a hard error (#96, #97, #102)
- Add first-class plugin and marketplace support with git and local sources;
  Claude Code adapter renders `extraKnownMarketplaces` and `enabledPlugins` into
  `settings.json`; new `marketplace-ls`, `plugin-ls`, and `plugin sync` CLI
  commands (#59)
- Add engine-neutral permission rule rendering into Claude Code `settings.json`
  with native suppression (deny is authoritative over allow/ask) (#34)
- Add cross-project tag-scoped memory recall via `turn_start` hook; tags
  validated before expansion to prevent metacharacter injection (#197)
- Add `--color <auto|always|never>` flag with `NO_COLOR` and `CLICOLOR_FORCE`
  support; colored markers in `tag-ls`, `scope-ls`, `bundle-ls`, `doctor`, and
  `status` (#62)
- Add scope matching via WiFi SSID, hostname, OS user, and project markers
  (e.g. `.llmenvrc`)
- Add bundle system for tag-activated environment variable groups; multiple
  bundles can be active simultaneously
- Add zsh and bash shell integration with throttled configuration sync via
  shell hooks
- Add scope-aware MCP server integration with automatic process lifecycle
  management and server binding configuration
- Add MIT and Apache-2.0 license texts with per-dependency attribution via
  `cargo-about`; `cargo deny` gates license policy in CI and on pre-push (#253)
- Add user documentation: getting-started guide, configuration schema reference,
  ICM topology/MCP integration guide, and updated README

### Changed

- **BREAKING**: Replace two-knob `cache.hashing: strict|version` +
  `cache.version_fidelity` config with single `cache.hashing: loose|normal|strict`
  (default `normal`); `normal` → `<adapter>/<version_mm>/<shape>/`, `loose` →
  `<adapter>/<shape>/`, `strict` → `<adapter>/<VERSION_TAG>-<content_hash>/`;
  existing configs using the old keys must migrate (#246)
- **BREAKING**: Write MCP servers to `mcpServers` object in `.claude.json`
  instead of standalone `mcp.json`; foreign keys are preserved on
  read-modify-write merge; remote servers now carry an explicit `"type"` field;
  `enabledMcpjsonServers` is no longer emitted (#244)
- Change config format from TOML to YAML (`~/.config/llmenv/config.yaml`
  replaces `config.toml`); `llmenv init` emits YAML; migrated from deprecated
  `serde_yaml` to `serde_yaml_ng` (#76)
- Change `hook-run` from multi-threaded to current-thread tokio runtime,
  reducing startup overhead on the agent hot path; fail-soft contract locked by
  integration tests (#186, #187, #189)

### Fixed

- Fix `llmenv prune` counting symlinks as removed when unlink failed; failures
  are non-fatal but now logged and reported under a separate `failed` list (#255)
- Fix corrupt `.llmenv-manifest.json` being discarded silently; parse failure
  now emits a `tracing::warn!` (#247)
- Fix deep-merge producing duplicate sequence entries, making
  `merge(merge(x)) != merge(x)`; all write paths normalize on insert (#107,
  #108, #109, #110, #111)
- Fix path traversal detection to parse path components instead of substring
  matching; catches trailing `foo/..` patterns the old checks missed (#65)
- Fix shell variable name validation
- Fix shell metacharacter escaping in exported variables
- Improve error messages with operation context and actionable guidance

### Security

- Validate env var names at source in `build_and_materialize` in addition to
  the final emission loop, preventing injection in the `export NAME=...` shell
  contract (#67)
