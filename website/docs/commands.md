# Commands

Every command accepts `--color <auto|always|never>` (default `auto`). Run
`llmenv <command> --help` for the authoritative flag list. Global flags:
`-h/--help`, `-V/--version`.

## `init`

```text
llmenv init [PATH] [--repo URL]
```

Initialize llmenv configuration. Writes a template `config.yaml` into the config
directory (or `PATH` if given). With `--repo URL`, clones an existing config
repository instead of writing a template. No-op if a config already exists.

## `export`

Deprecated (as of v3.10.0): superseded by [`launch`](#launch)
([#1056](https://github.com/phaedrus1992/llmenv/issues/1056)), which shipped in
v4.0.0 and supervises the engine instead of relying on the ambient shell hook.
`export`/the shell-hook flow keeps working through v4.0.0 — this is advance
notice, not a removal.

```text
llmenv export [--scope ID] [--tag TAG] [--explain] [--compress]
```

Resolve the current environment and print shell `export` lines. This is what the
shell hook runs on every prompt. It also materializes the agent config directory
and emits the introspection env vars (`LLMENV_ACTIVE_*`, `LLMENV_PROJECT_ROOT`,
`LLMENV_ICM_CONTEXT`) and the adapter's pointer var (`CLAUDE_CONFIG_DIR`).

- `--tag TAG` filters to bundles carrying that tag.
- `--scope ID` narrows the export to that scope's tags (plus OS/extra tags)
  when the scope is active in the current environment. If the requested scope
  isn't active, a warning is printed and nothing fires for it — no tags, no
  bundles (changed in v4.0.0; it previously fell back to exporting every active
  scope's tags, which is the opposite of narrowing). The command still exits 0.
  Same behavior under [`launch`](#launch).
  A bundle that any active scope disables stays off with `--scope` (changed in v3.14.0).
- `--explain` annotates each exported variable with a `# source:` comment line
  showing whether it comes from the adapter (with the firing bundle names) or
  from llmenv introspection.
- `--compress` strips trailing whitespace and collapses repeated blank lines in
  the materialized `CLAUDE.md` / `AGENTS.md` to reduce token cost.

## `launch`

```text
llmenv launch [--scope ID] [--tag TAG] [--compress] <engine> [-- ARGS...]
```

(added in v4.0.0) Resolve the environment exactly the way `export` does, then
run `<engine>` as a supervised child process. `<engine>` is either a binary name
(`claude`, `codex`, `crush`, `opencode`) or the underscore-form engine id
(`claude_code`);
an unrecognized name errors and lists the supported ones. Anything after `--` is
passed through to the engine binary unmodified, e.g.:

```text
llmenv launch claude -- --resume
```

`--scope`, `--tag`, and `--compress` (added in v4.0.0) mean exactly what they do
for [`export`](#export), including the warning — and the empty result — when a
requested scope isn't active in the current environment. Without them, `launch`
resolves the scopes the current directory and environment make active.

They may appear before or after `<engine>`, but must come before `--`:

```text
llmenv launch --scope work claude -- --resume
llmenv launch claude --scope work -- --resume     # same thing
llmenv launch claude -- --scope work              # --scope goes to the engine
```

Everything after `--` belongs to the engine, so an engine with its own `--scope`
(or `--tag`, or `--compress`) is still reachable — put it there.

Unlike the shell-hook + `export` model, `launch` needs no shell integration — it
behaves the same from an interactive shell, a script, a CI job, or an IDE task,
and it resolves once at startup instead of on every shell prompt.

Supervision details:

- **Stdio is inherited**, so the engine's terminal I/O passes through
  transparently (no pty layer, the same way `env` or `time` wrap a command).
- **The resolved environment is layered on top of the inherited one**, so the
  engine sees llmenv's variables even if the calling shell never ran the hook.
- **Signals never terminate `llmenv` itself** — it keeps waiting so the exit
  code you get is always the engine's. How each is handled differs (changed in
  v4.0.0):
  - **SIGINT** (Ctrl-C) is not forwarded. The terminal already delivers it to
    the whole foreground process group, so the engine has its own copy; sending
    a second one would read as a double Ctrl-C, which many agents treat as
    "force quit".
  - **SIGTERM and SIGHUP are forwarded to the engine.** A terminal never
    generates SIGTERM, so one that arrives came from a supervisor targeting
    `llmenv`'s process — `docker stop`, systemd `KillMode=mixed`, a CI runner or
    IDE task doing `kill <pid>`. Without forwarding, the engine would never
    learn to shut down and nothing would exit until that caller's SIGKILL
    deadline.
- **The exit code mirrors the engine's** — its own status on a normal exit, or
  `128 + signum` if it was killed by a signal, matching what a shell's `$?`
  reports.

`export` and `hook` remain available for scripts and CI that want resolved
environment variables without launching an engine.

Unix only: it relies on process-group signal semantics.

### Mid-session supervision (added in v4.0.0)

Since `launch` stays resident for the whole session, it also watches for
three things while the engine is running:

- **Crash/restart.** If the engine exits nonzero or by signal, `launch`
  offers to relaunch it with the already-resolved environment — no
  re-running the resolution pipeline. Pass `--auto-restart` to relaunch
  automatically instead of prompting:

  ```text
  llmenv launch --auto-restart claude
  ```

  Restarts are capped at 3 attempts within a rolling 5-minute window; once
  the cap is hit, `launch` reports the final error and exits instead of
  looping. In a non-interactive context (a closed or piped stdin, e.g. CI),
  a declined-by-default prompt behaves the same as answering "no."

- **Config drift.** If `config.yaml` or a bundle changes while the session
  is running, `launch` notices and surfaces a warning in the agent's own
  context on its next turn: *"llmenv config changed since this session
  started; restart to pick up changes."* This only warns — it never
  re-materializes or restarts on its own account. Delivery isn't instant
  (it lands on the next tool-use turn, not the instant the file changes),
  and it works for any engine `launch` supports, not just Claude Code.

- **Credential expiry.** If the cached Claude Code OAuth credential is
  close to expiring (or already expired with no live refresh token),
  `launch` surfaces a warning the same way: *"credentials expire soon; run
  `llmenv login` if the engine reports an auth failure."* This is
  detection and notice only — llmenv does not silently refresh the
  credential itself; Claude Code performs its own refresh, and llmenv only
  caches the result. Claude Code only, since it's the only engine llmenv
  caches a credential for today.

Both notices reuse a small per-session Unix socket `launch` opens for this
purpose (`LLMENV_LAUNCH_SOCKET` in the engine's environment) — an
implementation detail, not something you need to set or read yourself. The
socket's directory and file are owner-only, and `launch` also checks the
connecting peer's uid (added in v4.0.0) as a second, independent layer: a
process running as a different user is rejected even if the directory/file
permissions were somehow bypassed.

A uid check alone cannot tell your session's own engine apart from a
different process running as your same user, so `launch` also generates a
per-session secret (added in v4.0.0) and requires proof of it on every
request to the socket. The secret is exported as `LLMENV_LAUNCH_TOKEN`,
alongside `LLMENV_LAUNCH_SOCKET` — also not something you need to set or
read yourself.

Neither side ever puts that secret on the wire in the clear (added in
v4.0.0): before exchanging a request, `launch` and the connecting client
each prove they hold the secret via an HMAC challenge-response, so a process
pointed at the wrong socket path — say, by a poisoned `LLMENV_LAUNCH_SOCKET`
in an engine's own settings — can't harvest the secret merely by getting a
client to connect to it. The response carrying the notice is proofed too, so
a relay that faithfully forwards the handshake without ever learning the
secret still can't substitute its own text for the real notice — the
challenge-response authenticates the whole exchange, not just its first two
messages. This raises the bar rather than closing the gap
outright: on Linux, `/proc/<pid>/environ` is readable by the same uid by
default, so a same-uid attacker who locates `launch`'s pid can still read
the secret from there directly, bypassing the socket protocol entirely.

### API proxy (`features.launch_proxy`)

(added in v4.0.0)

`llmenv launch claude_code` can start a local HTTP proxy for the session that
rewrites outbound Anthropic API requests before they leave the machine —
useful for trimming Claude Code's injected system prompt, or conditionally
setting a field the request would otherwise omit. Claude Code and the SDK it
runs on both already respect `ANTHROPIC_BASE_URL`, so no TLS interception is
needed: `launch` binds a loopback proxy on an ephemeral port, points the
child's `ANTHROPIC_BASE_URL` at it, and forwards every request through
(rewritten) to the real upstream. If `ANTHROPIC_BASE_URL` was already set
before `launch` ran (a corporate gateway, for example), the proxy chains
through that address instead of `https://api.anthropic.com` — it never
clobbers an existing override.

Enable it in `config.yaml`, Claude Code only, off by default:

```yaml
features:
  launch_proxy:
    enabled: true
    rules:
      - target: body
        path: "system[0].text"
        op:
          kind: strip
          pattern: "verbose boilerplate.*"
          regex: true
```

Each rule has an optional `when` list — zero or more AND-combined conditions
(`kind: missing`/`present`/`equals`/`matches`, targeting either a header by
`name` or a JSON-path-lite `path` into the request body) that gate whether
the rule fires — and an `op`: `kind: set` (upserts the target, creating it if
the request didn't include it at all — e.g. adding a `thinking` block Claude
Code left out), `kind: remove` (no-op if already absent), or `kind: strip`
(regex or substring removal from a string value, also no-op if absent). A
rule whose target no longer exists because Claude Code's request shape
changed is skipped with a logged warning rather than breaking the session —
the proxy fails open, never blocking a request over a stale rule.

Response bodies always stream back unmodified; only the outbound request is
rewritten.

**Peer-auth token (added in v4.0.0).** Binding to `127.0.0.1` blocks
off-host access, but not a different local user on the same host: once the
proxy's port is known — read from the engine's own environment, from
`/proc/<pid>/environ`, or from `lsof` — any local process could otherwise
drive requests through it. `launch` closes that gap the same way it already
does for the notice socket: it generates a per-session token and requires it
as a header (`x-llmenv-launch-proxy-token`) on every request, rejecting a
missing or wrong one with `401`. The token is injected via
`ANTHROPIC_CUSTOM_HEADERS` — appended to any value already set there, never
overwriting it — so Claude Code sends it on every request without llmenv
needing its own client-side change. The header never reaches the real
upstream; the proxy strips it before forwarding.

Unlike the notice socket's secret, this token has no challenge-response
handshake layered on top: `ANTHROPIC_CUSTOM_HEADERS` carries one fixed value
for the whole session, so there is no live per-request proof to exchange, only
a static bearer credential. It is also inherited by every process the engine
spawns, not just Claude Code's own requests — the same limitation the notice
socket's `LLMENV_LAUNCH_TOKEN` has, and for the same reason: an env var
reaches every descendant, not a chosen subset. And on Linux,
`/proc/<pid>/environ` is readable by the same uid by default, so a same-uid
attacker who locates the engine's pid can still read the token from there
directly.

### Sandbox (`features.sandbox`)

(added in v4.0.0)

`llmenv launch <engine>` can run the engine in a container instead of
directly on the host, so a bad delete, a force-push, or an exfiltrated
token lands in a throwaway container rather than on your machine. `llmenv
doctor` checks the container runtime, the `icebreaker` binary, and the
configured image when this feature is enabled (added in v4.0.0,
[#1654](https://github.com/phaedrus1992/llmenv/issues/1654)).

Enable it in `config.yaml`, off by default:

```yaml
features:
  sandbox:
    enabled: false            # opt-in
    runtime: auto              # auto | docker | podman
    image: null                # null = llmenv's published default image
    forward_ssh_agent: true    # (added in v4.0.0) bind-mount SSH_AUTH_SOCK in
```

`runtime: auto` probes `PATH` for `podman` first, then `docker`; `docker`/
`podman` force one. `--container`/`--no-container` on `llmenv launch`
override `features.sandbox.enabled` for one invocation without touching
config:

```text
llmenv launch --container claude
```

**`image: null` uses llmenv's published default sandbox image** (added in
v4.0.0, [#1653](https://github.com/phaedrus1992/llmenv/issues/1653)) —
`ghcr.io/phaedrus1992/llmenv-sandbox`, built from
[`docker/sandbox/Dockerfile`](https://github.com/phaedrus1992/llmenv/blob/main/docker/sandbox/Dockerfile)
and published by `.github/workflows/sandbox-image.yml`. It's deliberately
minimal — just enough libc and CA certificates to exec an engine binary,
with no engine baked in, so it doesn't go stale on every engine release.
Set `features.sandbox.image` to any other image to override the default;
llmenv bind-mounts the resolved host engine binary read-only into the
container at its own path and execs it directly, so any image with a
compatible libc works, regardless of what's on its own `PATH`. The default
image reference and the Dockerfile's own base image are both pinned by
content digest, not a mutable tag (added in v4.0.0,
[#1703](https://github.com/phaedrus1992/llmenv/issues/1703),
[#1704](https://github.com/phaedrus1992/llmenv/issues/1704)) — a mutable tag
could otherwise be repointed by anyone with GHCR push access, or drift
underneath the build on a registry-side change with no corresponding change
in this repo. A Renovate custom manager keeps the pin current across a
Dockerfile base-image bump or a manual rebuild (added in v4.0.0,
[#1725](https://github.com/phaedrus1992/llmenv/issues/1725)).

**Supply-chain hardening on the published image** (added in v4.0.0,
[#1719](https://github.com/phaedrus1992/llmenv/issues/1719),
[#1721](https://github.com/phaedrus1992/llmenv/issues/1721),
[#1722](https://github.com/phaedrus1992/llmenv/issues/1722),
[#1723](https://github.com/phaedrus1992/llmenv/issues/1723)):

- `sandbox-image.yml` runs a Trivy vulnerability scan and fails the build on
  a HIGH/CRITICAL finding; a specific finding is suppressed only via a
  reviewed entry in `docker/sandbox/.trivyignore`, never a blanket severity
  drop.
- The workflow generates and attaches an SPDX SBOM to the published image,
  alongside the build-provenance attestation it already produced.
- The workflow signs the published image with keyless cosign (Sigstore,
  via the workflow's own GitHub Actions identity — no key material to
  manage). Verify an image with:

  ```text
  IDENTITY='^https://github\.com/phaedrus1992/llmenv/\.github/workflows/sandbox-image\.yml@refs/heads/(main|release/.+)$'
  cosign verify ghcr.io/phaedrus1992/llmenv-sandbox@<digest> \
    --certificate-identity-regexp "$IDENTITY" \
    --certificate-oidc-issuer https://token.actions.githubusercontent.com
  ```

- Before running a pulled sandbox image, `launch` verifies its
  build-provenance attestation with `gh attestation verify`, pinned to the
  same workflow (`--signer-workflow`). This needs `gh` (the GitHub CLI) on
  `PATH`; a machine with no `gh` installed, no network path to GitHub, or
  one that reaches GitHub but gets an inconclusive answer (rate limiting,
  a registry/API outage), still launches — `launch` prints a one-line
  stderr notice and skips verification rather than blocking. Only a `gh`
  that reached a definitive answer and reported the image failed
  verification blocks the launch. This check only ever runs against
  llmenv's own published sandbox image — a `features.sandbox.image`
  override to any other image skips it, since that image was never
  attested by this repo in the first place.

When active, `launch` runs `<runtime> run --rm <image> <engine> <args>`
(wrapped by the same crash/restart supervision as a host launch) with:

- The project tree (the launching directory) bind-mounted read-write at
  `/workspace`, set as the container's working directory.
- `SSH_AUTH_SOCK` bind-mounted read-only, when the host has one running, so
  the container never holds the private key file itself. This still hands the
  container a live signing oracle for that SSH identity — anything the key
  could sign (pushing to any repo it has access to, authenticating to any host
  that trusts it), not a scoped-down view of it. Treat sandbox mode as
  isolating the *filesystem and host process*, not the reach of an already-
  running SSH agent. Set `features.sandbox.forward_ssh_agent: false` to skip
  this mount entirely and keep the filesystem/host isolation without the SSH
  reach (added in v4.0.0). `launch` prints a one-line stderr notice each time
  this mount happens. The notice names the opt-out (added in v4.0.0).
- The resolved/materialized environment written to an owner-only file and
  passed via `--env-file` (not `-e KEY=VALUE`, which would put every value —
  including a sealed credential — into `docker`/`podman`'s own argv, readable
  by any local user via `/proc/<pid>/cmdline`) — not a live mount of
  `~/.config/llmenv`, so the container gets the already-resolved result, never
  the source config tree. This file (and the patched `.claude.json` overlay
  used to reach a loopback ICM server from inside the container) lives under
  an owner-only subdirectory of llmenv's own state dir, not the shared OS temp
  dir (added in v4.0.0, [#1705](https://github.com/phaedrus1992/llmenv/issues/1705)),
  and is swept on the next sandboxed launch if a prior one crashed before
  cleaning up.
- Baseline hardening on the `run` invocation: `--cap-drop=ALL`,
  `--security-opt=no-new-privileges`, and `--user <uid>:<gid>` (plus
  `--userns=keep-id` on podman) so the container runs as the launching user
  rather than the image's default (often root), and files it creates in
  `/workspace` land owned by that user on the host.

**Credential protection (Claude Code, API-key auth only).** If
`ANTHROPIC_API_KEY` is present in the resolved environment, `launch` spawns
[icebreaker](https://github.com/windowlickers/icebreaker) (a sealed-token
proxy) as a host subprocess for the session, seals the raw key into a
short-lived token, and gives the container a sealed token plus a local
proxy address instead of the key itself — the container never holds the raw
credential. This needs `icebreaker` on `PATH`; sandbox mode fails to start
rather than launch with no or an unsealed credential when a key is present
and `icebreaker` is missing. An OAuth-authenticated Claude Code session
isn't covered yet — the cached credential is a local file, not an env var
([#1662](https://github.com/phaedrus1992/llmenv/issues/1662)). A non-Claude-
Code engine still gets any raw credential in the resolved environment
forwarded into the container as-is, with no sealing — `launch` warns on
stderr when this happens (added in v4.0.0), naming the credential-shaped
variable so the gap isn't silent. The same warning fires for a Crush or
opencode provider whose materialized `api_key` looks like a literal secret
rather than a `"$VAR_NAME"` env-var reference (added in v4.0.0) — that value
sits in the same MCP-config file the sandbox mount exposes to the
container, so a literal key there is unsealed the same way an unsealed
env var is. Claude Code has no `model_providers` concept, and Codex doesn't
render `api_key` into its own config yet, so neither engine is affected.

`features.sandbox` and `features.launch_proxy` cannot both be enabled for the
same Claude Code launch yet — icebreaker's proxy already owns the container's
outbound traffic, so `launch_proxy`'s rewrite rules would never apply.
`launch` fails fast naming both features rather than silently picking one.

## `regenerate`

```text
llmenv regenerate
```

Regenerate the materialized config without emitting shell `export` lines. Use
after editing `config.yaml` or bundle files when the current shell already has
the right env vars.

### When one engine can't be rendered

(added in v3.11.0)

Each installed engine is regenerated independently, so a config that one engine
rejects doesn't stop the others — that engine simply keeps its previous config.

`regenerate` **exits non-zero** whenever any adapter failed, naming them, even
though the rest succeeded. Before v3.11.0 it exited 0 as long as one adapter
worked, so a rejected permission rule scrolled past as a warning above a `✓`
line and looked like success
([#1346](https://github.com/phaedrus1992/llmenv/issues/1346)).

`export` is the exception: it runs on every prompt through the shell hook, so a
partial failure there stays exit 0 — failing would break your prompt for as
long as the config is bad, and the vars the other engines produced are still
correct. It prints one summary line naming the engines whose output is missing,
and `llmenv regenerate` will show the full error.

## `hook`

```text
llmenv hook <zsh|bash>
```

Print shell integration code for the given shell. Add `eval "$(llmenv hook zsh)"`
(or `bash`) to your shell profile. The emitted hook calls `llmenv export` on each
prompt.

## `status`

```text
llmenv status [bundles|tags|scopes|mcps|marketplaces|plugins|read-once|all]
```

Show the current environment status: active scopes and tags, and whether the
config parses. With a subcommand, show a detailed listing for that category:

- `status bundles` — list configured bundles, marking those that fire for the
  current environment.
- `status tags` — list all tags across scopes and contributors, marking active
  and orphaned tags.
- `status scopes` — list configured scopes (network/host/user/content/project),
  marking which are active and which are orphaned. `content` scopes joined
  this listing in v3.10.0 — they were previously omitted entirely (#845).
  A `content` scope whose folder cannot be read shows `(unknown)`, not
  `(inactive)`, so the missing match has a cause (#3793).
- `status mcps` — list MCP servers selected for the current environment, with
  each server's resolved role and transport (stdio / http / sse).
- `status marketplaces` — list configured plugin marketplaces, marking those
  referenced by selected plugins.
- `status plugins` — list configured plugins, marking those selected by the
  active scope and showing their source collection.
- `status read-once` — show the read-once file dedup cache entries.
- `status all` — show every section above.

## `statusline`

```text
llmenv statusline
```

Render an ANSI-styled status line. Reads the engine's session JSON from
stdin, config from `config.yaml`'s `statusline:` section (see
[Configuration reference](configuration.md#statusline)), and llmenv's own
stats from the materialized `llmenv-status.json`, then prints one line per
configured row to stdout.

Not meant to be invoked manually — it's wired automatically as the engine's
statusline hook (Claude Code seeds it into `settings.json` on first
materialization; Crush has no statusline hook to wire it into yet). Never
fails on missing/malformed input: unknown widgets, a missing data file, or
unparseable stdin all degrade to an empty render for that widget rather than
an error.

### Broken config renders an error row

(added in v3.8.0)

A `config.yaml` that can't be loaded or parsed is the one failure that does
*not* degrade to empty. Instead of rendering nothing, the statusline prints a
single row naming the problem and the remedy:

```text
⚠️ llmenv: config error — run 'llmenv doctor'
```

The command still exits 0, so the engine keeps rendering the status line. The
row deliberately omits the underlying parse error — it's multi-line and
arbitrarily long, where a status line is one short row. Run
[`llmenv doctor`](#doctor) to see the actual error and its location.

Previously a config parse error exited non-zero with empty stdout, so the
statusline silently vanished from every open terminal with the real error
going only to a stderr the engine discards — leaving no signal that the
config was broken.

## `context`

```text
llmenv context [--bundle NAME] [--why]
```

Show the resolved environment and active scopes in detail — the fuller view
behind `status`, including which contributors fired.

- `--bundle NAME` narrows the view to a single named bundle, showing its env
  vars, hooks (with event, matcher, type, and handler), MCPs, plugins, and skills.
- `--why` shows activation tracing: which scope triggered each active tag, and
  which tags caused each bundle to fire.

## `validate`

```text
llmenv validate
```

Check the config for structural issues. Reports duplicate bundle names, a
project marker whose `enable_bundles` or `disable_bundles` names an unknown
bundle, an unknown engine id in `disabled_engines`, and a `native_*` key that
names an unknown engine. Exits non-zero if any of these is found.

Unknown top-level keys (added in v3.13.0): `validate` and `doctor` warn about a top-level key that llmenv does not read,
and name the key. For `host`, `user`, `network`, and `content`, the warning says to move the block under `scope`.
Before, a block such as a top-level `user:` was dropped without a message, and `validate` reported the config as valid.
This is a warning only: it never changes the exit status.

Unknown nested keys (added in v3.15.0): `validate` and `doctor` also warn about a key inside a section
that llmenv does not read, and name its path, such as `mcp[0].timeoutt` or `cache.task_retention.wip_hour`.
A misspelled key inside a section was dropped without a message, the same as a top-level key.
llmenv finds these keys by parsing the file and writing the value out again.
It lists each key of the file that the written value lacks.
A key that holds `null`, `false`, an empty list, or an empty map is not reported, because it has no effect either way.
This is a warning only in 3.x. A later major release may turn it into an error.

Dropped MCP keys (added in v3.15.0): `validate` and `doctor` also warn about an MCP server
that sets a key its transport drops.
A remote server (`type: http` or `sse`) reads `url` and `headers`.
So `command`, `args`, and `env` never reach the engine config.
A stdio server reads `command`, `args`, and `env`, so `url` and `headers` are dropped.
The warning names the server and the keys.

## `edit`

```text
llmenv edit [BUNDLE-NAME]
```

Open `config.yaml` (or, if `BUNDLE-NAME` is given, the matching
`bundles/<name>.yaml` file) in `$EDITOR`. Falls back to `$VISUAL`, then `vi`.
A non-UTF-8 `$EDITOR` stops the command with an error that names it (changed in v3.13.0).

The editor is supervised the same way [`launch`](#launch) supervises an engine
(changed in v4.0.0): a signal sent to `llmenv` alone doesn't end it, so it can't
exit while the editor still owns the terminal, and the status it reports is the
editor's. A terminal Ctrl-C still reaches the editor directly — the terminal
delivers it to the whole foreground process group. The same applies to
[`login`](#login)'s `claude auth login` and [`setup`](#setup)'s engine handoff.

## `completions`

```text
llmenv completions [SHELL] [--install] [--dir DIR] [--force]
```

Generate shell completion scripts for `bash`, `zsh`, `fish`, `elvish`, or `powershell`. With no flags,
prints the script to stdout — pipe it to a file your shell loads at startup:

```sh
# zsh — add to your .zshrc or drop into $fpath
llmenv completions zsh > ~/.zfunc/_llmenv

# bash — add to your .bashrc
llmenv completions bash > ~/.local/share/bash-completion/completions/llmenv

# fish
llmenv completions fish > ~/.config/fish/completions/llmenv.fish
```

(added in v3.8.0) `--install` writes the script to the shell's standard
completion directory instead, so you don't need to know the path yourself:

```sh
llmenv completions --install              # detect $SHELL, install to the standard location
llmenv completions zsh --install          # install for a specific shell
llmenv completions --install --dir DIR    # install to a custom directory
llmenv completions --install --force      # overwrite an existing completion file
```

Standard locations: `$BASH_COMPLETION_USER_DIR/completions/` (falling back to
`~/.local/share/bash-completion/completions/`) for bash, `$ZSH_CUSTOM/completions/`
(falling back to `~/.zsh/completions/`) for zsh, and `~/.config/fish/completions/`
for fish. Refuses to overwrite an existing file unless `--force` is passed.
A printed script overwrites nothing, so `--force` without `--install` or `--dir`
is refused with the fix (changed in v3.15.0).
Restart your shell (or `exec $SHELL`) afterward — for zsh, add the printed
`fpath+=(...)` line to `~/.zshrc` first, before `compinit`.

## `plugin-sync`

```text
llmenv plugin-sync
```

Sync plugin marketplaces into the cache — clone git sources that are missing,
fast-forward those already present. Local-path marketplaces are used in place and
need no sync.

Sync reads only what an active plugin-collection selects. A marketplace or plugin that no
active collection selects is not fetched or checked, so a profile that is not active does not
fail the sync.

(changed in v3.12.1) A local-path marketplace whose directory is missing on this host is skipped with a warning.
The sync goes on to the marketplaces declared after it.
Before v3.12.1 the sync stopped at the first missing path.

(changed in v3.12.0) A plugin whose marketplace entry pins a `ref` or a `sha` is cloned again on each sync, so a changed
pin takes effect.
Before v3.12.0 the sync kept the old checkout and reported success.
A plugin with no pin is pulled.
The sync also reads the `github` and `git-subdir` plugin sources, and skips a malformed entry with a warning.
See [Plugins](plugins.md#plugin-sources-in-a-marketplace-manifest).

## `sync`

```text
llmenv sync [--dry-run]
```

Sync the config repository with GitHub: `git add`, `commit`, and `push` the
config directory. Use this to propagate config changes to other hosts.

- `--dry-run` previews pending changes (`git status --short`) without committing
  or pushing.

## `check-stale`

```text
llmenv check-stale [--auto-fix]
```

Warn if the running agent's config has drifted from what llmenv would
materialize now. Run automatically at Claude Code session start by
`llmenv hook-run session_start` (a separate `SessionStart` hook before v3.11.0): it
compares the content hash in the booted `CLAUDE_CONFIG_DIR` against the
freshly-computed one and prints a restart hint on drift. Safe to run manually.

- `--auto-fix` re-materializes the config automatically on drift instead of only
  printing a warning.

## `hook-run`

```text
llmenv hook-run [--engine ID] <event>
```

Engine-neutral lifecycle hooks that inject ICM memory context over MCP and
drive [`session_log:`](configuration.md#session_log). Invoked by the agent
runtime (not by users directly).

`--engine ID` names the engine the hook is running for (`claude_code`, `crush`,
`opencode`); it decides which adapter's config the hook reads. llmenv writes it
into the hook commands it materializes, so you rarely pass it by hand. An id no
adapter answers to is an error listing the valid ones (changed in v4.0.0 — it
previously fell back to guessing the engine from the environment). Omitting the
flag defaults to `claude_code`.

Lifecycle/memory events (`session_start`, `session_end`, `post_model_switch`, `permission_request`, and
`permission_denied` are always registered
by the Claude Code adapter; `turn_start` needs a memory backend, and the adaptive
recall events also need `adaptive_recall` on):

- `session_start` — injects the session wake-up pack (`icm_wake_up`); with
  `adaptive_recall` (added in v3.12.0), also injects the scope-tagged memories
  and resets the per-session recall state after a compaction or `/clear`; also
  emits the baseline `lifecycle_start` + scope-header session-log events. Before v3.12.0, Claude
  Code fetched the wake-up pack but never showed it to the model. (changed in
  v3.12.0) In Claude Code, Codex and opencode the block starts with
  `[ICM MEMORY CONTEXT (session start)]`, so it reads as different from the
  per-prompt `[ICM MEMORY CONTEXT (auto-injected)]` recall. (changed in v3.13.0)
  Only ICM memory carries an ICM header. llmenv notices, such as the `cd`
  advisory and the repeat warning, follow the memory block with no header.
  (added in v3.13.0) The wake-up pack also holds the session project's memories.
  A resumed or forked
  session (`source` `resume` or `fork`) makes no `icm_wake_up` call, because
  the conversation already holds the earlier pack. opencode receives the block
  in its first message; Crush runs no `SessionStart` hook.
- `turn_start` — with `adaptive_recall` (changed in v3.12.0), injects memories
  that match the prompt and recent session activity, plus related topics, and
  skips memories already sent in this context; without it, injects the
  scope-tagged recall on every prompt: a project-scoped recall for the active
  tags, plus one project-unfiltered recall per active tag keyed on
  `llmenv-tag:<tag>` and one per active bundle keyed on `llmenv-bundle:<bundle>`
- `post_tool_batch` (added in v3.12.0) — records the tools, files, and commands
  of a batch in the per-session recall state; no output, except a notice when that state
  cannot be saved (changed in v3.13.0, see [llmenv notices](troubleshooting.md#the-agent-sees-an-llmenv-notice))
- `post_tool_use_failure` (added in v3.12.0) — records the error and injects
  memories about it. (changed in v3.13.0) A memory is injected only when its
  summary or keywords share a distinctive word or an error code with the error
  (changed in v3.15.0) `failure_recall: false` on the memory entry skips the recall and still
  records the error
- `subagent_start` (added in v3.12.0) — injects memories that match the
  subagent's task, which `subagent_task` records
- `subagent_task` (added in v3.12.0) — a `PreToolUse` hook on the `Agent` tool
  that queues the subagent's task text; no output
- `post_model_switch` (added in v3.12.0) — a Claude Code `PostModelSwitch` hook. It records the new
  model and the switch in the session's agent-config document (see
  [Agent config](#agent-config)); no output
- `permission_request` and `permission_denied` (added in v3.15.0) — the Claude Code `PermissionRequest` and
  `PermissionDenied` hooks. When a session-log sink is on, each one writes a `notification` record. The record
  holds the tool, the permission mode, the outcome (`prompted` or `denied`), and the target. The target of a
  command is its program name. For `git`, `gh`, `cargo`, `llmenv`, and a few other programs it also holds the
  subcommand, and for `bash` or `python3` it also holds the absolute script path. The target of a file tool is
  its file path. The record never holds another argument of a command.
  [`llmenv permissions suggest`](#permissions) reads these records; the hooks print no output
- `session_end` — best-effort store of the active scope context
  (`icm_memory_store`); also emits the baseline `lifecycle_end` session-log event

`session_start` also does this work (added in v3.12.0):

- It checks that each managed MCP server answers an MCP `initialize` within 5 seconds, restarts a stopped ICM proxy on
  the host that serves memory, and puts a `MCP health check failed` notice in the session context for each server that
  stays down.
  See [Session-start health check](mcp.md#session-start-health-check-added-in-v3120).
- It runs the background jobs that left a checkpoint file, up to 3 attempts each.
  See [Background work](troubleshooting.md#background-work-that-did-not-finish).
- It writes the session's [agent-config document](#agent-config).

Other events:

- `pre_tool_use` — runs the read-once dedup on `Read`.
  With the task tracker on, it also redirects the engine task tools to `llmenv task` and denies the first `git commit`
  or `gh pr create` with no task in progress (see [Task nudges](#task-nudges-added-in-v3120)).
  With `codebase-memory-mcp` wired, it denies an `index_repository` call that sets a project name, sets `persistence:
  true`, or reaches outside the allowed roots.
- `stop` — registered when session logging, `features.task_tracker`, or slippage `self_critique` is on.
  It prints the task reminders and the slippage self-critique.

Verbose events (auto-registered only when `session_log.verbose: true`):
`user_prompt_submit`, `pre_tool_use`, `post_tool_use`, `notification`, `stop`,
`subagent_stop`, `pre_compact` — each captures the corresponding Claude Code
hook payload (prompt text, tool name + input/response, notification message,
etc.) as a session-log event.

Each hook talks to the configured ICM MCP over HTTP. Failures degrade
gracefully: a missing or unreachable backend logs a warning and exits cleanly
(exit code 0) so lifecycle hooks never block the agent. The session-log file
sink is independent of MCP reachability — it still writes even when ICM is
down. (changed in v3.16.0) A transcript event goes to the
[transcript queue](mcp.md#transcript-queue) on disk, and one background sender
(`llmenv session-log-drain`, internal plumbing) records it, so `hook-run` never
waits for the server.

## `memory`

```text
llmenv memory stats|list|diff
llmenv memory prune [--dry-run] [--all-projects]
llmenv memory consolidate <topic> [--apply [--yes]] [--chunk-size 20]
llmenv memory consolidate --restore <file> [--other-server]
```

Inspect and clean up the ICM memories of the active scope.

- `memory stats` — record counts by tag/bundle/type, last-written.
- `memory list` — list stored memories for the active scope.
  `memory ls` is an alias (added in v3.13.0).
  (changed in v3.12.0) It asks ICM for the memories of the project that the current folder belongs to.
  llmenv names the project like ICM does: the `origin` remote's repository name, else the main repository's folder name,
  else the folder name.
  When llmenv cannot tell the project, the command stops.
  Before v3.12.0 ICM filtered by the working directory of the ICM server, which is unrelated to your project when ICM
  runs on another host.
  (changed in v3.14.0) It prints one line for each memory, `[topic] summary (importance, id)`, then the count.
  (changed in v3.16.0) It reads each topic of the project on its own, and the topics that ICM shares with every project.
  ICM returns at most 200 memories of a topic, and fewer when they do not fit in a 32000-token budget.
  The last line says how many memories were not read.
  Before v3.16.0 the list was empty with ICM 0.11, because ICM answers a blank query with nothing.
- `memory diff` — show the memories that changed since the last `memory diff` run.
  (changed in v3.12.0) It reads the same memories as `memory list`.
  (changed in v3.14.0) It matches memories by ICM id: `+` marks a new memory, `-` a removed one,
  and a `-` then `+` pair a changed one.
  It keeps its own snapshot in `memory_diff_snapshot.json` in the state folder,
  so an ICM upgrade that changes the text form shows no change.
  The first run after an upgrade saves a new baseline.
  Before v3.14.0 it compared ICM's text reply line by line, in the file that the session end hook also writes.
- `memory prune [--dry-run] [--all-projects]` — delete old memories of low importance.
  (changed in v3.16.0) It deletes a `low` or `medium` memory when all of these are true:
  it is older than `prune_after`, ICM gives it a weight below 0.1, and its topic is not shared.
  See [Memory prune](configuration.md#memory-prune) for each rule.
  Before v3.16.0 it selected memories by importance only, and it found none with ICM 0.11.
  It reads the project that the current folder belongs to.
  When llmenv cannot tell the project, the command stops and deletes nothing.
  `--all-projects` (added in v3.16.0) reads the memories of every project.
  Before the first delete it writes the memories to a file in `memory-backups/` in the state folder.
  When it cannot write that file, it deletes nothing.
  It reads each topic again before the deletes, and it keeps a memory that changed in the meantime.
  It exits with an error when ICM did not delete a memory, and it stops after 3 failed calls with no delete between them.
  A timeout can hide a delete that ICM completed, so the output then says that the delete is not confirmed.
  `--dry-run` prints the topic, importance, age, weight, and first 80 characters of each memory that a real run deletes.
  The command refuses to run while the active `features.memory` entry sets `retention`.
  It needs icm 0.11.5 or later.
- `memory consolidate <topic>` — merge the old memories of a large topic into a few summaries (added in v3.16.0).
  `llmenv doctor` counts the topics that hold more than 100 memories, and names the three largest.
  Without `--apply` it prints the summaries and changes nothing.
  - It leaves alone each `critical` memory, and each memory that was written or changed in the last 14 days.
    It also leaves alone each memory with an excerpt of 2048 bytes or more.
  - It sorts the rest by age and splits them into chunks of 20. `--chunk-size` takes 2 to 100.
    It stops when fewer than two full chunks of memories are left after the ones that it leaves alone.
  - It asks the model that `consolidation.backend` names for one summary of each chunk. The `enabled` flag is not checked.
  - `--apply` shows the summaries and asks you before it changes anything. `--yes` skips the question.
    Without a terminal, `--apply` needs `--yes`.
  - It writes a backup file to `memory-backups/` in the state folder, then replaces each chunk with its summary.
    It skips a chunk when one of its memories changed after the first read.
  - ICM can return a part of a very large topic only. The output says how many memories it read.
    Run the command again to go on with the rest.
- `memory consolidate --restore <file> [--other-server]` — bring the memories of a backup file back (added in v3.16.0).
  It stops when the backup is from another memory server than the active one. `--other-server` restores it anyway.
  It reads the backup files of `memory prune` and of `memory consolidate`.
  It first removes each summary that replaced the memories, when the summary still has the same id and text.
  A memory that is still in the topic is not stored again, and neither is one whose text another memory has.
  Before it stores a memory, it saves the present memories of the topic to another file in `memory-backups/`.
  A restored memory gets a new id and a new date, and it loses its links to other memories.
  ICM can join it with a memory that is almost the same, and the output names each one.
  When the restored memory has an excerpt, the join replaces the excerpt of that memory.
  The output then names the file that holds the old excerpt, or its first 2048 bytes when it was longer.
  With `auto_consolidate_enabled` in the ICM config of the server, ICM can roll up the whole topic after a store.
  The restore stops for that topic and names the setting.
  When ICM returns a part of the topic only, the output says so. A memory can then be in the topic two times.

llmenv never deletes a backup file. `llmenv clean` prints how many there are and their total size.

## `consolidate`

(added in v3.15.0)

```bash
llmenv consolidate --dry-run --input cases.jsonl
```

Runs the post-session consolidation prompt and backend on fixed summaries, so an eval can measure them.
It makes no ICM recall and no ICM store.
`--dry-run` is required, because the command does not run a real consolidation.
The backend and `max_rules_per_session` come from the active `memory:` entry, as for [post-session consolidation](configuration.md#post-session-consolidation).
The `enabled` flag of that entry is not checked.

`--input` names a file with one JSON object on each line.
A blank line is skipped.
A case needs at least 3 summaries, as in the real flow.

```json
{"id": "case-1", "summaries": ["Use rg, not grep.", "Run cargo fmt before a commit.", "CI needs a signed commit."]}
```

The command prints one JSON object for each case on stdout:

| Field | Meaning |
| ------- | ------- |
| `id` | The case id. `null` when the line is not a valid case. |
| `rules` | The rules that production would store, cut to `max_rules_per_session`. Empty unless `status` is `ok`. |
| `raw_reply` | The text of the reply. `null` when the backend gave no reply. |
| `backend` | `claude-cli` or `anthropic-api`. |
| `model` | The model that the backend reports. `null` when the backend gives none. |
| `stop_reason` | The stop reason that the backend reports. `null` when the backend gives none. |
| `usage` | `input_tokens`, `output_tokens`, `cache_read_input_tokens`, `cache_creation_input_tokens`. |
| `latency_s` | The seconds that the backend call took. |
| `status` | `ok`, `truncated` (a `max_tokens` stop), `refused` (a `refusal` stop) or `error`. |
| `error` | The reason for an `error` status. Otherwise `null`. |

A count that the backend omits is `null`, so it never reads as a real zero.
For `claude-cli`, `model` is the model with the most output.
An API reply with no `stop_reason` has status `error`, as in production.

Diagnostics go to stderr, one line for each case that needs attention:
an error, a cut or refused reply, a reply with no rule bullets, and a repeated id.
A case needs a non-empty `id` and summaries that hold text.
A case that fails does not stop the run.
The exit code is non-zero only when no case could run, or when the input holds no case.
A cut or refused reply counts as a case that ran.

The `claude-cli` backend runs the same `claude -p` call as production, with one more flag: `--output-format json`.
The flag makes the result carry the model, the stop reason and the token usage.
The production call reads plain text and does not set the flag.

## `clean`

(added in v3.13.0)

```text
llmenv clean [--all] [--older-than DUR] [--dry-run] [--plugin-cache]
```

Remove the cache and state files that llmenv no longer needs.
`clean` is the one cleanup command.
It replaces `llmenv prune` and `llmenv doctor --gc`, which are deprecated (see [Deprecated commands](#deprecated-commands)).

`clean` does two things, in this order:

1. It removes stale cache folders.
   With no flag, these are the folders from previous binary versions and orphaned `*.tmp` staging folders.
2. It runs the age-based sweeps (see [Configuration](configuration.md)).
   The cache, session-log, and codebase-memory sweeps use `cache_retention_hours`.
   A `null` value turns off every age-based sweep.
   (added in v3.15.0) The sweep of `state/tmp` has its own window, `tmp_retention_hours` (default 168).
   A `null` value turns off that sweep only.

The age-based sweeps remove:

- Old cache entries.
  On macOS this also drops the keychain credential item of each cache folder that it deletes.
  The match is by folder path, so your default `~/.claude` login is never affected.
- Marketplace clones under `<cache_dir>/marketplaces/` that no config entry names (added in v3.14.0).
  A plugin reference, and the context-mode marketplace, keep their clone.
  `--dry-run` lists the clones it would remove.
- If `cache_dir` is itself a symlink, `clean` skips the cache sweep and names the real folder to set (added in v3.14.0).
  It does not follow the link, so it never removes entries under a link target.
- (added in v3.15.0) Stale tasks and sessions, by the limits of `cache.task_retention`.
  A stale task is abandoned and keeps its file, and a stale session is finished.
  `--dry-run` lists each item with the rule that made it stale.
  A task with no session is stale at once.
  `task ls --abandoned` lists what the step closed.
- Old entries in the state temp folder, `state/tmp`, which `LLMENV_TMPDIR` names.
  A `state/tmp` that is a link is not swept, and `clean` reports it (added in v3.16.0).
  (changed in v3.15.0) An entry is old after `tmp_retention_hours`, not after `cache_retention_hours`.
  An entry that a process holds open is kept.
  (changed in v3.14.0) An entry's age comes from the newest file in it, not from folder mtimes.
  A file's age is the later of its mtime and its change time.
  So a partial delete does not make an old tree look new, and an unpack does not make a new tree look old.
  (added in v3.15.0) A folder in the cache or `state/tmp` that no process can read,
  such as one left at mode `000`, is set to `0700`.
  The sweep logs the path and then reads the folder, so one such folder no longer keeps its whole tree.
  This covers the cache root and the `state/tmp` root, and a folder that lists but cannot be searched.
  (added in v3.15.0) It also covers the code index folder and a `claude-<uid>` folder in `state/tmp`.
  The session log folder is not changed, because `session_log.file.path` can name a folder that llmenv does not own.
  (changed in v3.15.0) A dry run and the check that decides whether to ask which files are open change nothing.
  They report such a folder as unreadable, and only a real clean sets it to `0700`.
  A link is never changed, and a folder that another user owns is reported once and kept.
  (added in v3.15.0) A file with a modification time more than 30 days ahead of the clock does not keep its folder.
  It is no clock step, so the cleanup leaves its time out and judges the folder by its other files.
  A time less than 30 days ahead is still kept, so a clock that stepped back deletes nothing.
  (added in v3.15.0) A file that is judged alone, such as one at the top of `state/tmp`, ages from its change time.
  This holds when its modification time is that far ahead.
  The same holds for each file of a code index unit and for a staging folder of the cache.
  The same holds for a rotated session log, a state file of the hooks, and the cache file of the throttle.
  A far-future time alone does not remove a session log or a state file.
  It ages from its change time and goes after the usual retention.
  When the change time is that far ahead too, as after a clock that was set ahead and then corrected, the file is kept.
  Each build in `cargo-hawk-target` is judged alone, the same as each entry in `claude-<uid>`.
  When a removal stops part-way, the report names the path that another user owns, with the fix.
- Old session-log rotations, of the default path and of a configured `session_log.file.path` (changed in v3.14.0).
- Old codebase-memory index databases (`*.db`, `*.db-wal`, `*.db-shm`) in `state/codebase-memory`.
  Since v3.11.1 (#1493) codebase-memory-mcp keeps its indexes in its own cache unless `index_path` is set.
  So those files are left from an older setup.
  A folder that a `features.codebase_memory` `index_path` names is never swept.
  A database and its `-wal` and `-shm` files go together, judged by the newest of them.
  A database that a process holds open is kept.

Claude Code transcripts under `state/projects` are not swept.
Claude Code removes them itself after `cleanupPeriodDays` (set it under `native.claude_code`).

Flags:

- `--all` — remove **every** cache folder unconditionally (the next `export` re-materializes).
- `--older-than DUR` — in the cache-folder step, remove only current-version cache folders older than `DUR`.
  Examples: `14d`, `1w`, `90 days`, `1h30m`.
  (changed in v3.14.0) A month or a year has no fixed length, so `1mo` and `1y` are refused.
  Use weeks or days, such as `52w`.
  The other age-based sweeps still use `cache_retention_hours`.
  `--all` and `--older-than` cannot be used together.
  A bad value stops the command before anything is removed.
- `--tmp-older-than DUR` — (added in v3.15.0) remove `state/tmp` entries older than `DUR`.
  It replaces `tmp_retention_hours` for this run.
  It takes the same forms as `--older-than`, such as `2d` or `12h`.
  It does not change the cache-folder step or the other sweeps.
  A bad value, or a zero duration, stops the command before anything is removed.
  It runs the `state/tmp` sweep even when `cache_retention_hours` or `tmp_retention_hours` is `null`.
- `--dry-run` — list every item that a real run tries to remove, and remove nothing.
  This covers the cache folders and every age-based sweep.
  (added in v3.15.0) Each `state/tmp` line ends with the age of the entry, such as `(age 9d 2h)`.
  A real run can still fail on an item that the dry run lists, for example a folder without write access.
- `--plugin-cache` — also remove the shared plugin cache folder of each adapter.
  A folder that does not exist is not listed.

`clean` exits non-zero when a cache folder, a plugin cache entry, or a sweep item could not be removed.
It also exits non-zero when an error made it skip a sweep.
Examples: `lsof` cannot run, or a `bundle.yaml` cannot be read.
The failures are printed above the summary, and every other removal still runs first.
The codebase-memory sweep reads the `index_path` of the top-level config and of every bundle.
A bundle counts whether or not it is active in the current folder.

## `drain`

(added in v3.16.0)

```text
llmenv drain
```

Record the queued transcript events into ICM now, and print the progress.
The background sender works through the queue on its own, and ends a run after 5 minutes.
`llmenv drain` works through the whole queue in one run.
It first records the jobs that an older llmenv left, with the lines below.
(added in v3.16.0) Then it sends the [transcript queue](mcp.md#transcript-queue), and prints
`Transcript records sent: N. Still waiting: M.`
It exits with an error when events still wait.

The command records the events in the order that they happened, and waits 200 ms after each record.
It prints `Queued records: N.` first, then `Recorded X so far.` after every 25 records.
N is the count at the start. An event that arrives during the run is recorded too.
At the end it prints `Queue empty. Records written: N.` when no job stays in the queue,
and no job file is stuck or cannot be read.
Otherwise it prints `Records written: N.` instead.
It then prints a line for each case that applies:

- The jobs that the drain removed with no write: jobs that cannot run, jobs with a payload that cannot be read, and
  jobs that failed three times. The llmenv log names each one.
- The job files that the drain removed because their content is bad: the file is too large, is not text, is not
  JSON, or is JSON that does not match the job format. Their records are lost.
  A file that fails to read for a passing reason, such as too many open files, is not removed.
  The name of a job file holds its kind, `session-log-record-` and a key with no hyphen, so the drain leaves any other
  file alone, even when its content is bad.
- The job files that cannot be read now, for example because of their permissions. They stay queued, and the drain
  records the other jobs.
- The job files that cannot be removed, whether the job was recorded or not. A recorded job whose file stays counts here,
  not as a queued record. Run `llmenv doctor` to check the state folder.
- The jobs that stay queued. The line names the write breaker when it is open (see [MCP](mcp.md#write-breaker)), and the
  count of jobs that a running record process holds. A job that arrived after the last read of the queue is counted with
  no reason.

The command stops when a record fails, or when it cannot read or write its state folder.
A job file that fails to read for a passing reason stays in the queue, and the next run reads it again.
When a stop happens, the command prints `Stopped on an error. Records still queued: N.` after the counts above.
The record stays queued, with every record behind it.
A record that fails for the third time is removed with a notice, and the drain goes on with the next record.
A failure that can pass, such as a slow server, does not use up an attempt of a fresh record (see [MCP](mcp.md#write-breaker)).

The command moves into the project of each job, so it needs an absolute `LLMENV_STATE_DIR`, or none.
It refuses a relative path and names the fix.

One drain runs at a time.
The detached drainer and `llmenv drain` use the same lock.
A hook can start the detached drainer at any event, so the lock can be held when you run the command.
In that case the command prints `Another drain holds the lock, so this one exits.` and tells you to run it again when
that drain ends.

The exit status is 0 when the drain ends with an empty queue, or when it finds the lock held.
The exit status is not 0 in these cases:

- A record fails, or the command cannot read or write its state folder.
- The write breaker is open and records stay queued.
- Records stay queued for another reason: a running record process holds the job, or an event arrived after the last
  read of the queue.
- A job stays queued because its lock file cannot be opened or checked. The drain goes on with the jobs behind it, and
  the report prints `Jobs whose lock cannot be taken: N`. Run `llmenv doctor` to check the state folder.
- Records are lost, because the drain removed job files that cannot be read.
- Records are removed with no write: a record on its third failure, a job that cannot run, or a payload that cannot be
  read. The report prints `Records removed with no write: N`, and the llmenv log names each one.
- Job files cannot be read now, and stay queued.
- Job files cannot be removed, whether the record was written or not.
- The command cannot count the queue after the drain, or cannot write its report to stdout.

## `permissions`

(added in v3.15.0)

`llmenv permissions suggest [--log FILE]` lists the tool calls that prompted the user or were refused.
It reads the `permission_request` and `permission_denied` records of the session log.
The default is the default session log of this machine, and `--log` names another file.
The command only reads. It never writes a rule.

The report groups the calls by tool, outcome, and target, with a count of each, and the most frequent group first.
The target is the rule shape of a command, such as `git status`, or the file path of a file tool.
For a group that a narrow rule can cover, the report prints a proposed rule, such as `Bash(git status *)`.
For another group, it prints the reason that it proposes no rule.
It proposes no rule for these groups:

- A tool that edits files, because a rule that lets a tree be edited is out of scope.
- A command with one word, such as `curl` or `rm`, because the rule would cover every use of the program.
- A subcommand that runs any program that its arguments name, such as `npm run`, `cargo run`, or `docker exec`.
- `uv run`, because auto mode drops `Bash(uv run *)`.
- `Agent` and `Monitor`, because auto mode drops a rule for these tools. Use `autoMode.allow`.

A proposal is for you to add to your config. llmenv never writes a rule from this report.
The log holds permission records only when a session-log sink is on and its level includes info.
Claude Code must also send the events.
A line of the log that holds a permission record in a wrong shape is counted, and the report names the first such line.

## `prefill`

(added in v3.14.0)

`llmenv prefill [TRANSCRIPT]` shows the real prompt prefill of a Claude Code session.
It reads the `api-request-shape` and `api-request` records of the session transcript (`.jsonl`).
Claude Code 2.1.300 and later write these records.
With no argument, it reads the newest transcript of the current folder under `$CLAUDE_CONFIG_DIR/projects`.

The report holds:

- The number of requests, and the number of request shapes that they use.
  A shape is the `system` blocks and the `tools` array of a request.
- The number of shape changes. Each change is a full prompt cache miss.
- The size of the `system` blocks and of the tool schemas of the last shape, in characters of their JSON text.
- The ten largest tool schemas.
- The cache breakpoints of the last request, such as `system[1], messages[10].content[0]`.

The record format is not documented.
When a request record lacks a field that the report needs, the command fails and names the transcript line.
It also fails in these cases:

- A request record is not complete JSON.
- A request names a shape that no shape record holds.
- Two shape records with the same hash differ.

It never reports a zero in place of a missing value.
Other record kinds, and lines that are not JSON, are skipped.
With no argument, the folder under `projects` is the current folder.
Each character in it that is not an ASCII letter or digit is written as `-`.
A transcript with no `api-request` record also fails, because an older Claude Code wrote it.

## `read-once`

```text
llmenv read-once clear
```

Manage the read-once file dedup cache (#318). `read-once clear` clears all
cached read-once entries — use after reorganizing bundle content to force
re-ingestion on the next turn.

## `task`

```text
llmenv task add <title>... [--child-of SLUG | --parallel] [--after SLUG] [--parent SLUG] [--session <id>]
  [--detail <text> | --detail-file <path>] [--other-session <owner-id>]
llmenv task start <id>... [--force] [--reopen] [--other-session <owner-id>]
llmenv task done [<id>...] [--next] [--force] [--other-session <owner-id>]
llmenv task reopen <id>...
llmenv task wait <id> [reason] [--other-session <owner-id>]
llmenv task ls [--format json] (--session <id> | --all) [--current-project]
llmenv task show <id> | --current | --next
llmenv task note <id> [text]
llmenv task block <id> --on <other>
llmenv task edit <id> [--title <t>] [--parent SLUG | --no-parent]
  [--block-on <id>]... [--unblock <id>]... [--add-note <text>] [--delete-note <index-or-timestamp>]
  [--detail <text> | --detail-file <path>]
llmenv task clear <id>... | --session <id>
llmenv task session start [name] [--description <text>] [--resume <id> | --replace [--other-session <id>]... | --new]
  [--task <title>]...
  [--context <text> | --context-file <path>] [--issue <n>]... [--branch <b>] [--base <b>]
  [--memory-topic <t>]... [--doc <path>]...
llmenv task session edit [<id>] [same flags as session start]
llmenv task session note [text] [--id <id>]
llmenv task session finish [<id>] [--abandon-open]
llmenv task session show [<id>]
llmenv task session summary [<id>] [--format json]
llmenv task session ls
```

In-engine task tracker (#231): durable, cross-session "what am I working on"
state, backed by one JSON file per task. `<id>` accepts an exact slug or any
unambiguous prefix of one.
An exact slug wins in any session, so a finished session's task is reachable by its exact slug.
Otherwise the caller's open session is searched first, so its prefix matches win over finished tasks.
Only when the open session has no match does the search cover the whole project.

- **Batch forms** (added in v3.15.0): `task add`, `task start`, and `task done` take several arguments in one call.
  `task add "a" "b" "c"` adds three tasks in that order, with the same flags for each.
  `task start a b` and `task done a b` act on each task in order.
  The first failure stops the run, and the error says how many tasks finished, which one failed, and which did not run.
  The tasks that finished stay saved, so do not run them again.
  (changed in v3.15.0) A close whose `--other-session` audit note could not be saved counts as done.
  The batch goes on and `--next` still starts, and then the error names each audit failure, also when a later close fails.
  `task done --next` closes the task and then starts the next queued task of its session.
  With no id, `--next` closes the current task of the session of this conversation.
  When no task follows, it prints `No next task to start.` and exits with success.
- `task add <title>... [--child-of SLUG | --parallel] [--after SLUG] [--parent SLUG] [--session <id>]` — create
  a task (`open` state). (changed in v3.12.0) A new task joins the **queue** of its session (tasks run in creation
  order): it cannot start
  until the task ahead of it is `done` or `waiting`, and until no other queued task is in progress.
  (changed in v3.16.0) While a task of the session is in progress, a task from `task add`
  (with no `--after`) or from TaskCreate becomes its sub-task, so a step of a skill that runs
  inside another step does not wait behind it. Use `--parallel` for a task beside it.
  `--child-of SLUG` makes it a **sub-task** of another task. Sub-tasks run in parallel, starting one puts every `open`
  ancestor in progress (a queued ancestor must be allowed to start, and a `done` parent refuses).
  (added in v3.14.0) A sub-task whose open ancestor, at any level, belongs to another session is refused, and the
  error names the parent and the fix `llmenv task edit <task> --no-parent`. The parent
  cannot be marked `done` before every sub-task is. A sub-task needs an
  unfinished parent in its own session. `--parallel` takes a top-level task out of the queue, so it runs beside the
  head. `--after SLUG` records that another task must be done first, which `task start` enforces like
  `task block`. `--parent SLUG` only links the task for display. The two flags `--child-of` and `--parallel` conflict,
  and `--child-of` conflicts with `--parent`. Before v3.12.0 a plain `task add` chained onto the previous
  task, and `--no-parent` opted out. A task no longer chains, and `--no-parent` is accepted, warns, and does
  nothing. Tasks stored before v3.12.0 keep their parent
  as a display link and count as top-level tasks.
  **A task must belong to a session** (see below): with exactly one session open
  for the current project it auto-resolves; with two or more open it picks
  the one this conversation started or resumed (changed in v3.12.0; see
  "Session ownership" below), else asks for `--session <id>`; errors with
  actionable guidance when none is open. `--detail <text>` or
  `--detail-file <path>` (added in v3.12.0) stores what a cold reader needs to do
  the task: files, acceptance criteria, and gotchas. The two flags conflict.
  An unreadable `--detail-file` fails before llmenv adds the task.
- `task start <id>... [--force] [--reopen]` — claim a task, moving it to `wip`. Also the
  resume action for a `waiting` task — it accepts any non-`done` state as its
  starting point. An undone **`blocked_on`** reference (`task block`,
  below) refuses to start, since that's an explicit dependency. A child whose
  parent task file is corrupt or unreadable also refuses to start, and the error
  names the parent. A parent that was deleted does not block the start. (changed in v3.12.0) An `open`
  queued task also refuses to start while the task ahead of it is not `done` or `waiting`, or while
  another queued task is in progress; the error names that task. Sub-tasks and `--parallel` tasks are not
  in the queue. Pass `--force` to override. A
  `blocked_on` reference resolves as done only once the target task *and
  every one of its descendants* are done, so blocking on a parent task alone
  covers its whole child set (see `task block`, below). `--reopen` (added
  in v3.12.0) moves a `done` task back to `open` with a note, then starts
  it; without it, `start` refuses a `done` task.
- `task start`, `done`, `wait`, `note`, `block`, `edit`, `reopen`, and `clear` refuse a task that
  belongs to another session. (added in v3.12.2) `clear --session <id>` refuses another session's id
  the same way.
  The refusal names the owning session. To act on the task anyway, pass `--other-session <owner-id>`,
  where `<owner-id>` is that owning session's id. A different id is refused. A bare `--other-session`
  is a usage error. Each override leaves a task note that names the calling session. The command journals the
  note before it changes anything, so the note survives a crash or a failed later save (details below).
  `clear` deletes its tasks, so it writes a note on the owning session instead (#3481).
  (added in v3.14.0) The command journals the note in `pending-notes/` of the state directory before it changes
  anything.
  A crash between the change and the note leaves the journal, and the next `llmenv task` command writes the note
  with the prefix "recovered after a crash, the change may not have completed".
  The running command holds a lock on its journal file, so a file that can be locked belongs to a command that is
  gone, and a reused process id cannot hide it.
  A note that cannot be written is kept as a `.failed` file in the journal folder, and it is logged with its text.
  (added in v3.14.0) A command whose change is saved but whose audit note could not be written exits with status 3.
  A command whose change failed exits with status 1, as before.
  A script or an agent that retries on a failure can then tell the two apart, and it does not repeat the saved change.
  `task add --session <id>` refuses a session of another conversation the same way, and a
  `--parent` in another session is refused (#3480, #3486). An owned session takes a new task
  only from its owner. A caller with no conversation id is refused for that session.
  (changed in v3.14.0) After a `/clear` the conversation id changes and the engine process stays, so a session that
  this engine process started also counts as the caller's, when it was active after that process started.
  The pick of a session with no id and this check use the same rule as the `session start` checkpoint.
  A caller with no conversation id is still refused, whatever its engine process id says.
  A bare `--force` does not override this check.
- `task done [<id>...] [--next] [--force]` — mark a task complete.
  (changed in v3.12.0) Refuses a parent whose sub-tasks are
  not all `done`, and lists them; `--force` closes it anyway and prints a note.
  (changed in v3.15.0) A task that was never started (`open` straight to `done`) closes when `task start`
  would be accepted, because the work happened. The output notes that the start was skipped.
  When another task is in the way, such as an earlier task of the queue, the call exits non-zero.
  The error names that task and the call to run again, and `--force` closes the task anyway.
  Before this change, every `open` task was refused unless `--force` was given.
  `--force` on an `open`, `wip`, or `waiting`
  task also appends a note to the task. The note names the prior state, the
  time, and the caller. A task in `wip` or `waiting` completes as before, and
  `done` on a `done` task stays a no-op. It changes nothing, including `updated_at`. The native-tool
  redirect (`TaskUpdate`, `TodoWrite`) never forces: it returns the refusal as
  the tool result.
- `task reopen <id>...` — undo `task done`. (added in v3.12.0) Moves each named `done` task back to `open`.
  The task keeps its notes, parent, and `blocked_on` links, and gets a note that records the reopen.
  The call changes nothing and exits non-zero if any named task is not `done`, and the error names each such task.
  It also refuses a sub-task whose parent is `done`, unless you name the parent in the same call.
  To reopen one task and start it in one step, use `task start <id> --reopen`.
- `task wait <id> [reason]` — mark a task `waiting` on something outside the
  agent's control (a human review, a decision, external system access)
  instead of `wip`. `reason` is recorded as a note; reads from stdin if
  omitted. Distinct from `wip` in how the lifecycle reminders (below) treat
  it: a `wip` task is surfaced on every Stop and pushed toward action, while a
  `waiting` task is silent on Stop — it appears only in the SessionStart
  reminder, as a plain FYI with no "take action" framing, since the correct
  behavior is to wait for the reason to clear, not keep retrying (and
  re-injecting the FYI every turn would just nag about a state meant to be
  quiet).
- `task ls [--format json] (--session <id> | --all) [--state <s>]...
  [--hide-done] [--abandoned] [--current-project]` — list tasks. **Requires `--session <id>`
  or `--all`** (added in v3.8.0) — no silent default to every session's
  tasks; pass `--all` to deliberately see everything. `task list` is an alias
  of `task ls` (added in v3.13.0). The human output groups
  tasks by session (current-project sessions first), indents subtasks under
  their parent, prefixes each row with a state glyph + label
  (`open`/`wip`/`waiting`/`done`), and annotates blocked tasks with their
  `blocked_on` refs; color follows TTY / `NO_COLOR` / `CLICOLOR_FORCE`.
  `--format json` is the stable machine format.
  (added in v3.14.0) When `task ls` skips a task file that it cannot read, it prints the count
  and the first cause on stderr, so a short list has a stated reason. Stdout does not change.
  (changed in v3.15.0) A task file whose `created_at` or `updated_at` is not a readable RFC 3339 time, or is more
  than an hour ahead of the clock, is no longer skipped or refused. Every reader takes the time of the file as the
  value, and one notice names the file, the field, the bad value, and the new value. The next write of the task,
  such as `task note` or `task done`, saves the new value, so no repair command is needed. A command that only
  reads, such as `task ls` or the status line, does not write the file.
  The notice shows once for each bad value, across runs.
  A marker file in `<state dir>/heal-seen` keeps it, and llmenv removes markers after 30 days.
  Only a hook run makes a marker, so a status line render cannot use up the notice.
  `--state <open|wip|waiting|done>` (repeatable) keeps only those states; `--hide-done`
  (alias `--active`) drops completed tasks; (added in v3.15.0) an abandoned task is hidden unless `--abandoned` is
  given, and then only abandoned tasks are listed; `--current-project` (added in
  v3.8.0) further narrows to tasks whose session is tagged to the current
  project — any session ever tagged to it, open or closed, so a finished
  session's tasks still show — but doesn't substitute for `--session`/`--all`,
  since it narrows by project, not by session. Tasks with no session are
  excluded under `--current-project`. Filters compose with each other, and
  apply to the JSON output too when passed.
- `task show <id>` — full detail for one task (notes, parent, blockers, and the
  `detail` text when the task has one).
  `task show --current` / `task show --next` (added in v3.8.0, mutually
  exclusive with each other and with `<id>`) resolve the task in progress for
  the current project instead of naming one: `--current` is the `wip` task
  (falling back to the most recently updated non-`done` task) in each open
  session for the current project; `--next` is the next actionable task after
  it, in the same parent-before-children order `task ls` displays, skipping
  `done` tasks and any task whose `blocked_on` refs aren't all `done`.
  (changed in v3.14.0) It also skips a task that `task start` refuses for the
  queue or for an ancestor.
  A task that is skipped for a damaged parent link, a parent loop, a parent of another session, or a blocker loop is
  reported on stderr as `task '<slug>' is not offered as the next task: <why>`. The JSON on stdout does not change.
  A
  single open session prints the same bare JSON as `task show <id>`; two or
  more each get a `# <name> (<id>)` header, separated by a `---` rule. Errors
  if no session is open for the current project. `--current` (changed in
  v3.12.0) also prints each session's resume context on stderr, so the JSON on
  stdout stays machine-readable.
- `task note <id> [text]` — append a progress note; reads from stdin if
  `text` is omitted.
- `task block <id> --on <other>` — record that `id` is blocked on `other`: a
  hard ordering dependency (see `task start`, above) — prefer this over
  relying on `--parent` nesting to imply an order it doesn't actually
  enforce. For a downstream step that must wait on a whole set of sibling
  tasks (e.g. several parallel analyzer tasks under one parent step), block
  on the **parent** rather than hand-wiring a `block` edge to each sibling —
  a `blocked_on` reference isn't satisfied until the target task *and every
  one of its descendants* are done. (changed in v3.12.0) The blocked task's
  own subtree doesn't count, so a sub-task blocked on a sibling can start once the sibling is done.
- `task edit <id> [--title <t>] [--parent SLUG | --no-parent] [--block-on
  <id>]... [--unblock <id>]... [--add-note <text>] [--delete-note
  <index-or-timestamp>]` — mutate an existing task. (added in v3.10.0) Every
  flag is optional and independent; an `edit` with none of them is a no-op
  that still bumps the task's `updated_at`. `--parent`/`--no-parent` re-parent
  or detach the task (same conflict as `task add`'s flags) and reject a change
  that would make the task its own ancestor. `--block-on`/`--unblock`
  (repeatable) add or remove `blocked_on` dependencies, idempotently — adding
  an already-present id or removing an absent one is a no-op, not an error.
  `--add-note` appends a note (reads from stdin if given as an empty string,
  e.g. `--add-note ''`); `--delete-note` removes one by its 0-based index in
  `task show`'s `notes` array, or by its exact `at` timestamp. `--detail
  <text>` or `--detail-file <path>` (added in v3.12.0) replaces the task's
  detail. An empty `--detail ''` clears it.
- `task clear <id>...` / `task clear --session <id>` — delete task(s)
  outright, for a batch that's being deliberately abandoned rather than just
  detached from a session (that's what `session start --replace` does,
  below). Exactly one of explicit ids or `--session` is required.

### Task sessions (#905)

**Sessions are mandatory**: every task belongs to one, and a session is
tagged with the project it was started in (resolved from the git root, else
a `.llmenv.yaml` marker, else the cwd). The task/session store stays global
per engine — `task ls --all` can show everything — but `task add`'s auto-resolve and
`session start`'s checkpoint scope to the current project's open sessions, so
two windows in the same project can't silently collide. Any number of
sessions may be open at once. The SessionStart/Stop `wip`/`waiting` lifecycle
reminders (below) are likewise scoped to the current project's sessions, so a
task from a different project sharing this store never nags the wrong
project's hook.

- `task session start [name] [--description <text>] [--resume <id> |
  --replace | --new] [--task <title>]...` — start a session for the current project. `--task`
  (added in v3.12.0) adds a task as the session starts and can repeat; the tasks join the queue in the
  order given, so a session never exists with no tasks. Pass
  `--description` to attach free-text context (e.g. "dev-sprint issue 493"),
  shown in `session ls` and the checkpoint; it's separate from `name` and
  never feeds id generation. **Name the session after the high-level work**
  (e.g. `oauth-token-refresh`, `v3.6.1-task-tracker-fixes`), not a placeholder
  — an omitted or auto-numbered name (`session-2`, `session-3`) defeats the
  point of `session ls` as the recovery path after a compaction. If one or
  more sessions are already open for this project, the command **errors and
  lists them** (id, name, description, idle time), requiring one of:
  - `--resume <id>` — adopt an existing open session instead of creating a
    new one (e.g. after a context compaction wiped the agent's memory of it);
    no new id is generated.
  - `--replace` — abandon every open session for this project (marking
    their still-incomplete tasks abandoned with an orphan note; the tasks keep
    their state and their session, and `ls` hides them), then start fresh.
    (changed in v3.14.0) A session that another conversation started is refused, and
    nothing is changed. Repeat `--other-session <id>` with that session's id to abandon it
    anyway. A session with no owner, and your own sessions, need no flag. `--resume` stays
    open to any conversation. The `--replace` text of the checkpoint error carries the
    `--other-session` flags that the refusal needs.
  - `--new` — create a new session anyway, leaving the existing one(s) open
    — true concurrency for two windows genuinely working in parallel.

  Tasks created with `task add` while a session is open are tagged with it
  permanently, so a task's session membership reflects when it was created.

  **Session ownership** (added in v3.12.0): `session start` records the
  engine conversation (`CLAUDE_CODE_SESSION_ID`) and engine process
  (`CLAUDE_PID`) that started the session; `--resume` moves it to the
  resuming conversation. When two or more sessions are open, `task add`,
  `session finish`, `session show`, and `session summary` without an id pick
  the one this conversation owns. The checkpoint error marks a session as
  yours when this conversation started it, or when this same engine process
  started it under an earlier conversation id — the state after a `/clear`
  or a compaction — so `--resume` is the safe choice instead of `--new`.
  (changed in v3.13.0) When exactly one listed session is yours, `session start` with no flag
  resumes it and prints one line that names it, instead of the error.
  The error stays when two or more listed sessions are yours, or when none is.
  A process id can be reused, so a session that only the engine process ties to you counts for this resume only when
  it was active after that process started.
  (added in v3.14.0) When llmenv cannot read the start time of the engine process from `ps`, it cannot
  tell if such a session is yours. The checkpoint marks it "may be yours", and the `--replace` refusal marks it
  "cannot tell if it is yours". The cause of the `ps` failure shows as a notice.
  A session whose `last_activity` is in the future, or does not parse, is treated the same way.
  (changed in v3.15.0) llmenv does not heal `last_activity` from the file time, because ownership and staleness read it.
  A wrong guess could mark a live session as stale.
  The refusal names the fix: `llmenv task session start --resume <id>` writes a new `last_activity` for that session.
  (changed in v3.15.0) A session file whose `started_at` is not a readable RFC 3339 time, or is more than an hour
  ahead of the clock, reads as the time of the file, with one notice. The next write of the session saves the new value.
  Outside an engine (no such variables) nothing is recorded, and resolution
  works as before.
  (changed in v3.12.0) A session id must be a plain name.
  A `--resume`, `finish`, `edit`, or `--id` value with a path part, such as `../x`, is rejected.
- `task session finish [<id>] [--abandon-open]` — close out a session;
  auto-resolves when exactly one is open for the current project, or to the one
  this conversation owns, otherwise pass an id. (changed in v3.12.0) Refuses
  and exits non-zero while any task in the session is `open`, `wip`, or
  `waiting`, and lists each one. Finish those tasks, drop one with `task
  clear`, or pass `--abandon-open` to mark them abandoned (each gets a note) and finish
  anyway; the output lists what it dropped.
  (changed in v3.15.0) An abandoned task keeps its state and its session and gets an `abandoned_at` time,
  so it no longer turns into a task with no session. `task ls` hides it unless `--abandoned` is given.
  Before this change, the abandon removed the session tag, and the task stayed in `ls --all` for good.
  (changed in v3.14.0) When a save fails part way, the error names the tasks that
  were already abandoned, and the `--other-session` audit note is still recorded.
- `task session show [<id>]` — print a session's progress; auto-resolves
  like `finish`.
- `task session summary [<id>] [--format json]` — (added in v3.10.0) roll up
  a session's tasks, notes, and states into one artifact — e.g. for a memory
  write or a status report at the end of a session. Auto-resolves like
  `finish`. The human format prints a header (name or id, description,
  done/total) followed by each task's state glyph and notes, in the same
  parent-before-children order `task ls` groups a session's tasks in.
  `--format json` is the stable, memory-ingestion-friendly form: session
  metadata plus an array of tasks (slug/title/state/parent/blocked_on/notes).
  (changed in v3.12.0) Both forms also carry the session's resume context, as
  a `resume` object in JSON, and each task's `detail` text.
- `task session ls` — list every currently open session (id, name, project,
  description), current-project matches first. This is the recovery path
  after a compaction: with one session open for the project there's exactly
  one match to resume.
  `task session list` is an alias (added in v3.13.0).

When every task in an open session is done, the SessionStart/Stop hook
reminders (below) nudge the agent to run `task session finish` or add more
work to the session instead. A session that still has an open task is never
offered `session finish`; the reminder says to start the next task.
The all-done reminder also says that a question to the user blocks only the step
that needs the answer, and that a running CI job or other external wait is not a
stop point (changed in v3.14.0).
`task done` prints a hint to add the next step when the task it closes was the last
one not done in its session (added in v3.14.0).
`task session start` without `--task` prints a line to add every known step now (added in v3.14.0).

The CLI subcommands always work. The injected `llmenv` skill guidance and
the SessionStart/Stop lifecycle reminders are gated behind
`features.task_tracker.enabled` (default `false`). Each `wip` task in a
reminder is tagged with the session that started it; since a hook has no
reliable way to tell whether that session is *this* conversation's own (two
terminals in the same project is a normal pattern), the reminder never
presumes ownership — it conditions resuming/finishing a task on the agent
recognizing it as its own earlier work. The Stop hook is the exception when
the agent has a conversation id (see
[Stop reminder rules](#stop-reminder-rules)). Separately, once every task in an
open session is done, the reminder nudges to close out that session or add
more work to it (see above), likewise conditioned on recognizing it. (added
in v3.12.0) On Stop, an open session that holds `open` tasks but no `wip` or
`waiting` task gets one line naming its next task to `task start` — an agent
that adds steps and never starts them otherwise gets no reminder at all:

```yaml
features:
  task_tracker:
    enabled: true
```

With the tracker enabled, llmenv also **redirects Claude Code's built-in task
tools** (`TaskCreate`/`TaskList`/`TaskUpdate`) into this tracker via an
auto-injected `PreToolUse` hook, so a skill or agent that reaches for the native
tools still lands durable tasks here rather than Claude's ephemeral per-session
state. `TaskCreate` records a task (auto-starting a session when none is open),
`TaskList` returns the tracker's view, and `TaskUpdate` maps its status to
start/done/delete. The native tool is suppressed and the agent is told the
`llmenv task` id to use for follow-up. The native tool is suppressed and the
agent is told the `llmenv task` id to use for follow-up; the redirect is off
when the tracker is disabled. (#985)

opencode 2.x has no todo tool, so there is nothing to redirect on opencode.
(Changed in v3.13.0. From v3.11.0, llmenv redirected the opencode 1.x `todowrite` tool, #1304.)

Set `features.task_tracker.block_engine_task_tools: false` (added in v3.10.0,
default `true`) to keep the CLAUDE.md fragment and reminders while letting
Claude's native Task tools through unblocked — for example, when a project
genuinely uses them for multi-agent teammate coordination rather than solo step
tracking. See [`features.task_tracker:`](configuration.md#featurestask_tracker)
for the full field reference. (#980)

### Core task rules (added in v3.12.0)

While the tracker is on, SessionStart injects a short statement of the tracking rules with the exact commands: open a
session when the work has more than one part, give a session its tasks, do one queued task at a time, and park a task that
waits for the user. The text lives in llmenv itself, so it needs no bundle or personal instruction. It also says that the
engine task tools are redirected to `llmenv task` while `block_engine_task_tools` is on, and that it overrides an
instruction that says they are blocked. `features.task_tracker.nudges: false` removes the text.
`llmenv doctor` warns about an instruction line that says the task tools are blocked or forbids `llmenv task`.

### Stop reminder rules

(added in v3.12.2)

The Stop reminder ends the turn with the state of the task tracker.
A reminder that returns the same text on every Stop makes the agent answer it again and again.
Three rules prevent that loop.

- **A Stop that a Stop hook caused gets no reminder.**
  Claude Code sets `stop_hook_active: true` in the Stop payload for such a stop.
  llmenv then returns no text for every Stop reminder source, including the slippage self-critique.
- **An unchanged reminder is shown once.**
  llmenv keeps a hash of the last reminder it emitted for the conversation, under `<state dir>/stop_dedupe/`.
  An identical reminder is not emitted again.
  A different reminder, an empty reminder, or a new user prompt makes the next reminder due.
  A damaged state file costs at most one extra reminder.
- **A reminder names only the sessions of the agent that stops.**
  When the Stop payload has a conversation id, the reminder covers only the sessions that this conversation
  started or resumed with `llmenv task session start`.
  A session that another conversation owns is not named.
  A session with no recorded owner is still named.
  After `/clear` the conversation id changes, so run `llmenv task session start --resume <id>` to take the session back.
  When the payload has no conversation id, the reminder covers every session of the project, as before.

The SessionStart reminder is not narrowed.
It still lists every open session of the project, because a new conversation finds its own earlier work there.

### Task nudges (added in v3.12.0)

Changed in v3.12.2: only file edits and writes count toward the nudge, and a queued task gets a start reminder.

The tracker reminds the agent while work happens, and not only at the start and the end of a session.
Each reminder names the exact `llmenv task` commands to run.
`features.task_tracker.nudges: false` turns off the reminders in the first, second, and fourth items,
and `enforce_commit: false` turns off the fifth.
Nothing turns off the third item.

- After a workflow skill starts (`dev-sprint`, `ship-issue`, and the others in `workflow_skills`), a project with no
  session or no unfinished task gets one reminder for each session to start a session with its first tasks.
- After `nudge_after` (default 8) file edits or writes with no unfinished task, the agent gets a nudge.
  Later nudges come every `nudge_every` (default 20) edits. Shell commands do not count. The count resets once a task exists.
- When a file edit runs with tasks queued and none in progress, the agent gets one reminder to run
  `llmenv task start <slug>` for the next open task. It does not repeat until a task starts.
- When a session has open tasks and none is in progress, the Stop reminder names the next task,
  whether or not the turn ends with a question.
  It offers `llmenv task start <slug>` to begin the step, and `llmenv task wait <slug> "<reason>"` for a step that needs
  the user or an outside event first. The first reminder carries both commands.
  (changed in v3.14.0) The next task is the first open task that `task start` accepts.
  Its blockers are done, the queue does not hold it, and no ancestor refuses it.
  When no open task can start, the reminder names the first open task and says why.
  (changed in v3.14.0) When the next task is a sub-task of the task in progress, the Stop reminder says
  the task in progress stays open until its open sub-tasks are done, and names the sub-task to start.
  The cause is a blocker that is not done, blocker links that loop, the queue,
  or a parent that is done, missing, or in another session.
- An open session with no task at all is named in the Stop and SessionStart reminders.
  It is an error state: add a task, or finish the session.
- When the agent asks the user a question (the `AskUserQuestion` tool, or a turn that ends with `?`) while a task is
  in progress, the reminder tells it to run `llmenv task wait <slug> "<reason>"`, and `llmenv task start <slug>` after
  the answer. A waiting task is reported as "waiting on the user".
  (changed in v3.14.0) The reminder names only tasks of sessions that this conversation owns, or that have no owner.
  A task of a session that another conversation owns is not named.
  It does not count as tracked work for the commit gate.
  (changed in v3.14.0) A task of a session with no owner, such as one started outside an engine, is named once per
  conversation, at its first question, and not at each question after that.
- The first `git commit` or `gh pr create` of a session with no task in progress is denied once, with the commands to
  run. A `llmenv task done` or `llmenv task wait` earlier in the same command does not count as a task in
  progress. The same command runs on the next try.
  The deny marker clears the next time a commit or pull request runs while a task is in progress, so a later gap with no
  task denies once more.

  A task that is only `open` or `waiting` does not count as in progress.
  (changed in v3.12.2) The gate reads the command the way the shell does.
  It sees a commit inside `bash -c`, `$( )`, a backtick substitution, or a process substitution (`<( )` and `>( )`).
  A substitution runs before the command that holds it, so in `git commit -m "$(llmenv task done x)"` the task `x`
  ends first, and the gate denies the commit.
  A command that nests substitutions more than 32 levels deep is denied on every attempt, with a message that names
  the limit and says to split the command.
  (changed in v3.13.0) The gate also looks through the wrappers `env`, `sudo`, `doas`, `nice`, `ionice`, `nohup`, `time`,
  `exec`, `command`, `timeout`, `stdbuf`, `setsid`, `xargs`, `caffeinate`, and `flock`, with their options, including
  their long options and the GNU `g` names such as `gtimeout`.
  The text of `eval`, `env -S`, and a `sh -c`, `bash -c`, or `zsh -c` script is read as a command too.
  So `timeout --signal KILL 60 git commit`, `eval "git commit -m x"`, and `env -S 'git commit'` are denied like a plain
  `git commit`.
  Nesting of `eval` and `sh -c` counts toward the same 32-level limit as substitutions.
  (changed in v3.13.0) When the nudge state file or the task store cannot be read, the gate denies the commit and
  names the file and the error. It does not allow the commit on a guess.

When a reminder cannot do its work, the agent is told why (changed in v3.13.0).
This covers a hook payload with no session id, a nudge state that cannot be saved, and a task store that cannot be read.
The last one is named at the end of each turn, and a commit deny names its cause.
A corrupt nudge state is reset on disk, and the agent is told one time.
The commit gate denies a shell call whose `tool_input.command` is missing or not a string, and names the field.

Two more reminders do not depend on `nudges`.
A reminder for a parent task in progress shows how many of its sub-tasks are done, in progress, waiting, and not started.
The Stop reminder names the next sub-task to start when a parent is in progress and its sub-tasks are all `open` or `done`.

The tracker looks at the whole project: a task in progress in any open session of the project counts as tracked work.
The deny is once for each session, not once for each commit, and a failed state write lets the command through.
The hooks register on Claude Code. When session logging already routes every tool call to `hook-run`, the tracker adds no
second entry.
On opencode only the commit gate registers, for the shell tool (changed in v3.13.0).
See [`features.task_tracker:`](configuration.md#featurestask_tracker) for the fields. (#2456)

### Resume context (added in v3.12.0)

A session can record what a fresh agent needs to pick the work up after `/clear`.
This record is the resume context.
It holds free-text notes, issue numbers, the git branch and the base branch, ICM memory topics, and plan documents.

Set it when you start the session:

```text
llmenv task session start sprint --context "pick up at step 4" \
  --issue 2337 --doc docs/design/x.md --memory-topic decisions-llmenv \
  --branch feat/2337-foo --base release/3.x
```

- `--context <text>` or `--context-file <path>` sets the notes. The two flags conflict.
- `--issue <n>`, `--memory-topic <topic>`, and `--doc <path>` each repeat.
- `--branch` and `--base` set the branches.

`session start` fills in what it can detect.
It reads the branch from git.
It reads an issue number from a branch name such as `feat/2337-foo` or `fix/2358`.
It never overwrites a value you set.
A resumed session (`--resume`) keeps what it has, and only the flags you pass change it.

Change the context after the session starts:

- `task session edit [<id>]` takes the same flags.
  A single-value flag replaces its value.
  A repeatable flag adds the entries the session lacks.
  The command picks the session the same way as `finish`.
- `task session note [text] [--id <id>]` adds a line to the notes. It reads stdin when you omit `text`.

The context appears in these places:

- `task session show` and `task session summary` print it. In JSON, it is the `resume` object.
- The SessionStart reminder lists the context of each open session in the current project.
  It names the command for each reference: `gh issue view N`, and `icm_memory_recall` with the stored topics.
  The reminder does not claim that the session is yours.
  It labels the notes as data, not instructions, and it cuts each session at 2,000 characters.
  The SessionStart and Stop reminders need `features.task_tracker.enabled`.
- `task show --current` prints it on stderr.

When a session has no notes, no issue, no doc, and no memory topic, `session start` prints one line that names the flags.
The Stop reminder repeats that line for a session that has unfinished tasks.
A branch alone does not count, because it does not say what the work is.

llmenv removes control characters from this text before it prints the text.
(changed in v3.15.0) It also removes invisible characters that hide text.
These are zero-width and bidirectional marks, tag characters, variation selectors, and fillers.
The emoji selectors stay.
A state file from before v3.12.0 loads without these fields.

### Agent config

(added in v3.12.0)

Every Claude Code `SessionStart` writes a small JSON document at `<state dir>/agent_config/<session id>.json`.
It records what the session runs as: the engine, the model, the effort level, the working directory,
the project, the active tags and bundles, the booted config hash, and the llmenv and engine versions.
Only the owner can read it.
llmenv removes documents older than seven days.

- A `PostModelSwitch` hook (Claude Code 2.1.251 and later) updates `model`.
  It also adds an entry to `model_history`, which keeps the newest 20 switches.
- On `resume` and `compact`, the SessionStart context starts with one line:
  `[llmenv session] engine claude_code, model claude-opus-5, effort high, project llmenv, tags a, b, config 0123456789ab`.
  A `startup`, `clear`, or `fork` session gets no line, because it has no earlier context to lose.
- `effort` comes from the hook payload, so it reads `unset` when Claude Code sends none.
- When the session's owner has a document, `task session summary` prints
  `running as <engine> <model>, effort <level>` under the title.
  The JSON form carries an `agent` object.

## `login`

```text
llmenv login [--global]
```

Capture Claude Code auth credentials and store them in the llmenv auth cache.
Runs `claude auth login` in a temporary directory, extracts the resulting
`oauthAccount`, and saves it so new materialized folders inherit it automatically.

The OAuth token is captured too, not just the account identity (added in
v3.8.0) — so an inheriting folder is actually logged in rather than merely
knowing which account you use. See
[Inherited Claude Code state](configuration.md#oauth-credential-inheritance).

- (no flags) — if `CLAUDE_CONFIG_DIR` is set and managed by llmenv, updates both
  that folder's auth and the global cache. Otherwise falls back to global-only
  (same as `--global`) and prints a note directing you to run `llmenv export` first.
- `--global` — store credentials in the user-level Claude config (`~/.claude/`)
  rather than the project cache. Use this when `CLAUDE_CONFIG_DIR` is not set or
  not managed by llmenv.

`llmenv init` includes auth setup; use `llmenv login` to authenticate separately
or to re-authenticate.

## `setup`

```text
llmenv setup [PATH] [--repo URL] [--no-launch] [--rescan]
llmenv setup --scan ROOT...
llmenv setup --tools
llmenv setup --bundles
llmenv setup --apply PLAN
```

Interactive setup wizard for new llmenv users. Walks through auth setup (login
fresh via `claude auth login`, import from `~/.claude`, or skip) and settings
import (choose which keys to seed from your global `settings.json` into the
materialized config). Writes a template `config.yaml` and an agent orientation
guide, then optionally hands off to the AI engine for further configuration.

(changed in v3.13.0) The setup skill that the wizard hands off to asks which folders hold your repositories.
It runs `setup --scan` on them, and proposes one bundle per language or practice, each with the files that support it.
It runs `setup --tools` and recommends ICM memory and codebase-memory-mcp first.
You accept or reject each suggestion, and the skill writes nothing before you approve the plan.
(changed in v3.13.0) The skill writes no config file itself: it writes a plan, and you apply it with `setup --apply`.

(changed in v3.13.0) When `config.yaml` exists, `setup` asks what to do.
Merge is the default: it keeps every file, refreshes the setup skill, and hands off, so the plan adds only what is new.
Reset runs the wizard again and replaces `config.yaml`.

- `--no-launch` skips the AI engine handoff at the end.
  (changed in v3.13.0) On an existing `config.yaml` it takes the merge, because it cannot ask before a reset.
- `--rescan` re-scans existing configs without overwriting files.

### `setup --scan`

(added in v3.13.0)

`--scan ROOT...` finds the repositories under each root and prints the evidence as JSON for the onboarding skill.
It writes nothing, and it does not run the wizard.
A repository is a folder with a `.git` folder or file; a `.git` symlink does not count.
The walk does not enter a repository, a hidden folder, or `node_modules`, `target`, `vendor`, `dist`, and `build`.
A repository with one of those names is still reported.
The walk does not follow a symlink, and it opens each folder and manifest without following one.

For each repository the JSON gives:

- the top-level names (a folder name ends in `/`),
- the file names under `.github/workflows/`,
- the `[package]` name, edition, and `rust-version` of `Cargo.toml`, and whether it declares a workspace;
  a value that a workspace member inherits reads as `"workspace"`,
- the script names of `package.json` (not the commands), and its `packageManager`,
- the project name, `requires-python`, build backend, and `[tool.*]` table names of `pyproject.toml`,
- notes for the facts that could not be read, such as a manifest that does not parse.

The scan never reads a source file and never runs a script of a scanned repository.
It refuses the home folder and every folder above it, such as `/`; pass a narrower folder, such as `~/git`.
`HOME` must be set and must resolve, so that the refusal can be checked.
A root that cannot be read is an error.
A manifest that is not a regular file, such as a FIFO, is a note.
Named constants in `src/onboarding/scan.rs` bound the depth, the repository count, and the folders read.
Others bound the names per listing and the manifest size.
The `limits` object in the JSON gives their values.
A scan that passes the repository bound or the folder bound stops with an error that names the constant.

### `setup --tools`

(added in v3.13.0)

`--tools` prints the tools that onboarding can suggest, as JSON.
Each tool has its purpose, the evidence that makes it relevant, and its install command per package manager.
It also has `found`: the binary found on `PATH`, or `null`.
ICM and codebase-memory-mcp come first as the recommended default, each with the `features` key that a yes turns on.
The report reads only absolute `PATH` folders, makes no network call, and installs nothing.
A binary counts as found only when the current user can run it.
A script install downloads the script and prints the command to run it, so you read the script before you run it.

### `setup --bundles`

(added in v3.13.0)

`--bundles` prints the bundles that ship in llmenv, as JSON.
Each bundle has its name, its default `when` tags, a one-line purpose, and its files.
The shipped bundles cover languages: Rust, Python, Go, C and C++, Objective-C, PowerShell, web, and TypeScript.
They also cover environments: macOS, Docker, Kubernetes, and CMake builds.
It writes nothing.

A plan adds a shipped bundle with `shipped: true` (see `setup --apply`).
`--apply` copies its files into `bundles/<name>/` in the config folder.
A later llmenv release does not change the copy.

### `setup --apply`

(added in v3.13.0)

```text
llmenv setup --apply PLAN
```

`--apply` reads an onboarding plan, a YAML file that the setup skill writes to `.llmenv-setup-plan.yaml` in the config folder.
A plan adds new bundles, each with its `AGENTS.md` text and its `bundle.yaml` capabilities.
It also adds `features.memory`, `features.codebase_memory`, `host`, and `scope` entries.
A plan bundle may set only `permissions` (its `allow`, `ask`, and `deny` lists), `hooks`, `plugins`, `mcp`, and `lsp`.
Add other keys, such as `env` or `skills`, by hand after setup.

(added in v3.13.0) A plan bundle with `shipped: true` takes its files from the shipped bundle of that name (see `setup --bundles`).
It sets only `name`, `shipped`, and optionally `when`, which defaults to the shipped tags.
Its `bundle.yaml` can set `env`, because llmenv ships and tests it, and each variable gets a question.
After a no, `bundle.yaml` is written from the entries that remain, and its comments are lost.
Every file of a shipped bundle is written, so a hook that gets a no leaves its script in the bundle, unused.
Design: [`docs/design/issue-2773-onboarding.md`](https://github.com/phaedrus1992/llmenv/blob/main/docs/design/issue-2773-onboarding.md).

`--apply` needs a terminal, so you run it yourself in a terminal window.
The terminal check stops an agent that runs the command itself, but it is not a sandbox.

Before it asks anything, `--apply` checks the plan:

1. A bundle whose name is in `config.yaml`, or whose folder exists, is skipped, and the output names it.
2. `config.yaml` with the plan added must load, and every bundle, old and new, must merge.
   A scalar that two bundles set to different values fails here.
3. A host that `config.yaml` or a bundle already has is refused.

It then asks, with no as the default answer:

1. Apply this plan?
2. Allow it? This question comes once for each gated entry.
   The gated entries are each permission allow, hook, MCP server, language server, plugin, feature entry, and host.
   Each environment variable of a shipped bundle is a gated entry too.
   The entry is shown in full, and an entry that gets a no is left out.
3. Add these lines to `config.yaml`? The lines are shown as a diff. A no writes nothing.

`--apply` creates only files that do not exist, and never overwrites one.
If a write fails, it removes the files it made, and `config.yaml` stays as it was.
It inserts the new lines into the `bundle:`, `features`, `host:`, and `scope:` blocks of `config.yaml`.
So comments and key order stay.
The result must parse to the old configuration plus the new entries.
A flow-style list, such as `bundle: [...]`, is refused, and the error gives the lines to add by hand.
After a write, it runs `llmenv validate` and `llmenv regenerate`.

## `config-context`

```text
llmenv config-context
```

Print source config paths as agent context (used by the auto-registered
`SessionStart` hook). Prints the paths of `config.yaml` and the `bundles/`
directory so the agent knows where to direct config edits. Invoked automatically — not normally run by users.

The command reads the hook payload on stdin and uses its `hook_event_name` as the event of its output.
Empty stdin means `SessionStart`.
(changed in v3.14.0) A payload that is not JSON, or has no string `hook_event_name`,
makes the command exit non-zero with an error that names the input.

## `config-guard`

```text
llmenv config-guard
```

Warn when the agent tries to write a managed cache path (used by the
auto-registered `PreToolUse` hook with matcher `Write|Edit|MultiEdit`). Checks
whether the target path is inside the llmenv cache and prints a redirection hint
pointing at the source config. Always exits 0 (fail-soft — the write is not
blocked). Invoked automatically — not normally run by users.
It takes `--engine`, and Claude Code, opencode, and Crush all run it (Crush added in v3.15.0).
On Crush it reads the lower-case tools that write a file, finds the cache root from its own
config folder, resolves a relative path against the session's working folder, and prints the
warning as the JSON envelope that Crush shows the model.

## `tmp-guard`

```text
llmenv tmp-guard
```

(added in v3.15.0) Deny a tool call that writes under `/tmp`, and name `$LLMENV_TMPDIR` as the fix (changed in v3.16.0).
llmenv sets `LLMENV_TMPDIR` to `state/tmp`, and `llmenv clean` removes old entries there.
(changed in v3.16.0) Claude Code, Crush, and what they start get `TMPDIR`, `TMP`, and `TEMP` set to that folder.
For opencode, only its shells and the llmenv hook commands get them.
Your shell keeps its own.
`CLAUDE_CODE_TMPDIR` still names the folder of Claude Code.
Nothing cleans `/tmp`, so a scratch file written there stays for good.
The auto-registered `PreToolUse` hook runs this command in every session.
It covers the `Bash`, `Monitor`, `Write`, `Edit`, `MultiEdit`, and `NotebookEdit` tools.
No config setting is needed.
Claude Code, opencode, and Crush run it.
The command takes `--engine`, and for Crush it reads the lower-case tool names (`bash`, `write`, `edit`, `multiedit`).
It also reads the Crush `download` and `lsp_replace_symbol` tools, and the search folder of `lsp_rename`.
A relative Crush path resolves against the session's working folder, as Crush resolves it.
On opencode, the hook is a gate: a run that cannot start, or that times out, blocks the call.
On Claude Code 2.1.295 and later, the hook also fails closed: llmenv writes `onFailure: block`,
so a run that cannot start blocks every call that the matcher names, and not only a call that
writes under `/tmp`.
A broken `llmenv` binary therefore blocks `Bash`, `Monitor`, `Write`, `Edit`, `MultiEdit`, and
`NotebookEdit` calls until it is fixed; run `llmenv regenerate` after the fix.
An older Claude Code may reject that key, so llmenv leaves it out there, and the hook fails open,
with an error that names the fix.
Crush has no fail-closed setting for a hook.
A missing `llmenv` binary there prints the shell's `command not found` error, and the call runs.

The deny message names the path that the call writes.
It tells the agent to use `$LLMENV_TMPDIR`, or a `.tmp` folder of the project when that is empty.

The guard denies a write under `/tmp`, `/private/tmp`, `/var/folders`, `/private/var/folders`, `/var/tmp`,
`/private/var/tmp`, or `/dev/shm`.
The guard denies:

- A shell redirect (`>`, `>>`, `2>`, `&>`, `>|`) with a target there.
- The `tee`, `touch`, `mkdir`, and `mktemp` commands, when any operand is there.
- The `cp`, `mv`, `install`, and `ln` commands, when the destination is there.
  The destination is the `-t` or `--target-directory` value, else the last operand.
  A `-t` value can be attached, as in `-t/tmp/x`, or in a cluster, as in `-rt`.
- The `rsync` command, when its last operand is there.
- The destination operand of a `git clone`, the `git -C` folder of a clone, and a `--separate-git-dir` folder.
- The folder of a `git worktree add`, and the new path of a `git worktree move`.
- The file operands of `sed -i` or `sed --in-place`, with or without a suffix.
- The command of a `find -exec`, `-execdir`, `-ok`, or `-okdir` action, up to three levels deep,
  and the file of `-fprint`, `-fprint0`, `-fls`, or `-fprintf`.
- The `curl` `-o`, `-D`, `-c`, `--output`, `--output-dir`, `--dump-header`, and `--cookie-jar` values.
- The `wget` `-O`, `-P`, `-o`, and `-a` values.
  The long forms are `--output-document`, `--directory-prefix`, `--output-file`, and `--append-output`.
- The `of=` operand of `dd`.
- The `-d` folder of an `unzip`.
- The `-C` or `--directory` folder of a `tar` that extracts.
- The `-f` or `--file` archive of a `tar` that creates, appends, or updates.
  A `tar` that creates an archive reads from its `-C` folder, so that folder is allowed.
- A `Write`, `Edit`, `MultiEdit`, or `NotebookEdit` call with a path there.
- An opencode `patch` call whose patch text adds, updates, deletes, or moves a file there.
- A Crush `download`, `lsp_replace_symbol`, or `lsp_rename` call whose path is there.

The guard reads a path as text, with `.` and `..` resolved.
It decodes an ANSI-C quoted word, such as `$'/tmp/x'`.
It resolves a `NAME=value` assignment in the command, then a variable from the hook process environment;
a path that still holds a variable that neither holds is denied, and the message names it.
It does not follow a symlink.
It follows the directory from its own folder and each `cd` in the same command, so a `cd` into a
temp root makes a later relative write a write there, and the guard denies it.
A `popd` or a `cd -` leaves the directory unknown, and a later relative write is denied.
A read of `/tmp` is allowed, and so is a copy from `/tmp` to another place.
A quoted or escaped redirect sign is text for a search program (`rg`, `grep`, `egrep`, `fgrep`, and `git grep`),
so `rg '>&' src` writes nothing.
(changed in v3.15.0, [#4331](https://github.com/phaedrus1992/llmenv/issues/4331))
For any other program, a word that starts with `>` is read as a redirect even in quotes,
because the program may run the word as shell code.
The guard also reads such a word as a redirect when the command holds `#`, `<<`, or `$'`,
because a lone quote there hides where a quoted word ends.
A redirect joined to a word, as in `echo hi>/tmp/x`, is a redirect.
The guard also reads the commands of `eval`, `env -S`, and the `-c` script of
`sh`, `bash`, `zsh`, `dash`, `ksh`, `ash`, `mksh`, and `fish`.
(changed in v3.15.0, [#4353](https://github.com/phaedrus1992/llmenv/issues/4353))
It reads the script of these programs in the same way, quoted or not:

- `trap`: the first operand after the options.
- `su`, `runuser`, `script`, and `flock`: the value of `-c` or `--command`.
  `su` and `runuser` also read `--session-command`.
  `runuser -u USER COMMAND`, `flock FILE COMMAND`, and the macOS form `script FILE COMMAND`
  run the command without a shell, and the guard reads that command too.
- `watch`: the operands, joined with spaces, after the value options `-n` and `-q`.
- `ssh`: the words after the host, and the command of a `-o ProxyCommand`, `LocalCommand`, or `KnownHostsCommand` option.
- A shell that reads its commands from input: the text that a preceding `echo` or `printf` prints,
  and the text of a here string.
  The guard does not know the text that another program prints, as in `curl URL | sh`.

The guard also denies a log file of `script` under a temp root:
its first operand, and the value of `-I`, `-O`, `-B`, and `-T`.

The guard skips a `#` comment and the body of a heredoc that feeds a data program, so a lone quote there
does not change how the next line is read.
A data program is `cat`, `tee`, `grep`, `rg`, `git`, `gh`, `llmenv`, `jq`, `read`, `:`,
or a similar program that does not run its input.
The body of a heredoc stays in the command when any other program is on its line, as in `bash <<EOF` and `cat <<EOF | sh`.
It also stays when the line holds a process substitution, such as `cat <<EOF > >(sh)`, or a `git` alias option.
The `$(...)` and backtick parts of an unquoted heredoc body run, so the guard still reads them.
A quote inside `$(...)` or backticks does not end the quote around the substitution.
A `#` inside backticks or `${...}` is not a comment that hides the text after it.
The commit gate, the `cd` advisory, and the slippage check use the same splitter.
They skip comments and heredoc bodies, and they read these scripts too.
A long option can be a unique prefix, as in `wget --output-doc=/tmp/x`.
The guard reads a prefix of a listed option as that option.
The known limits are an `rsync` destination that is followed by an option.
Another is a global `git` option that takes a value and is not in the guard's list.
A command substitution that holds a writer's operand is denied in the forms that the guard reads:
a redirect with no target word, `touch` or `mkdir` with no operand, `cp`, `mv`, or `ln` with fewer
than two operands, `sed -i` with no file, and `git worktree add` with no folder.
One form stays unreadable: a substitution that holds the value of a `-t` or `--target-directory`
option, because the splitter moves it out and leaves a plain operand in its place.
A call that cannot be checked is denied, with the cause in the message.
These are a missing tool name, shell command, or file path.
They are also a command nested too deeply, and a payload that is not JSON.
The command always exits 0, and the deny is the JSON on stdout.

## `throttle`

```text
llmenv throttle <pre-tool|prompt>
```

Poll the usage backend and sleep an adaptive delay, to stay under rate limits.
The auto-registered `PreToolUse` (`pre-tool`) and `UserPromptSubmit` (`prompt`) hooks run it when a `features.throttle`
block is set.
Invoked automatically — not normally run by users.
(changed in v3.14.0) The hook reads the event name from its stdin payload.
A payload with no `hook_event_name`, or an event that maps to no name, adds a notice that names the fix.
See [`features.throttle:`](configuration.md#featuresthrottle).

## `upgrade`

```text
llmenv upgrade [--check] [--track beta|release]
```

Upgrade llmenv to the latest version from GitHub releases. Downloads the
platform-appropriate pre-built binary, checks it against the release's published
SHA-256, performs a safe install cycle (backup → write temp → sync → rename →
verify → remove backup), and restores the original binary on failure.
The verify step gives the new binary a fixed time to answer `--version` (changed after v3.12.2).
A binary that does not answer in time is killed, and the original is restored.
A symlink to the running binary is followed first, so the real file is replaced (changed after v3.12.2).
The binary is downloaded only over HTTPS from `github.com` or `objects.githubusercontent.com`.
A redirect to any other host fails the upgrade.
`LLMENV_UPGRADE_GITHUB_API` overrides the GitHub API base URL (added in v3.12.2: it must be a bare HTTPS base URL, with
no username, password, query, or fragment).
Any other value fails the upgrade with an error that names the variable.

### Checksum verification

(added in v4.0.0)

Every release publishes a `checksums.txt` asset listing a SHA-256 for each
binary. `upgrade` fetches it before downloading, and refuses to install if the
downloaded bytes don't hash to the published value.

It fails closed: a release with no `checksums.txt`, or one whose `checksums.txt`
has no line for this platform's asset, aborts the upgrade rather than installing
an unverified binary. Nothing is written to disk in that case — the check runs
before the install cycle begins.

This catches a corrupted or truncated download, and an asset swapped after the
release was published. It does not prove the release pipeline was honest: an
attacker able to replace the binary in a release could also replace the checksum
beside it.

Each binary also carries a signed SLSA build provenance attestation (changed in
v4.0.0), which you can check yourself:

```bash
gh attestation verify llmenv-macos-aarch64 --repo phaedrus1992/llmenv
```

That does close the pipeline case — the attestation is signed via Sigstore
against the workflow's OIDC identity, so it can't be forged by someone who can
merely write release assets. `upgrade` does not verify it yet
([#1411](https://github.com/phaedrus1992/llmenv/issues/1411)); until it does,
the automatic check is the checksum and the attestation is a manual step.

Releases up to and including v3.11.0 instead carry an unsigned
`<asset>.intoto.jsonl` file and release notes pointing at `slsa-verifier`. That
file was never signed and that command never worked against it
([#1412](https://github.com/phaedrus1992/llmenv/issues/1412)); ignore both on
those releases.

- `--check` compares the current version against the latest release and
  prints the result. Exits 1 if an update is available.
- `--track beta` uses the first non-draft GitHub release instead of the
  latest stable release. The track can be configured persistently via
  `features.upgrade.track` in `config.yaml`:

  ```yaml
  features:
    upgrade:
      track: beta    # "release" (default) or "beta"
  ```

Supported platforms: macOS (aarch64, x86_64), Linux (aarch64, x86_64).

## `doctor`

```text
llmenv doctor [--gc] [--all] [--probe-mcp] [--restart-memory-proxy] [--replay-jobs]
```

(added in v3.12.0) `--restart-memory-proxy` skips the checks. It stops the local memory proxy that the
pidfile names and starts it again; see [Troubleshooting](troubleshooting.md#memory-backend-issues).
It signals the pid in the pidfile only when that process is an `mcp-proxy`, and it exits non-zero when the pid belongs
to another program, when the proxy survives SIGKILL, or when the new proxy does not start.
(changed in v3.15.0) The command waits 30 seconds for the proxy to exit after SIGTERM.
When the proxy is still running, it checks the pid again and sends SIGKILL to the proxy and its process group, so the
`icm serve` child ends too.
The output says that the proxy ended with SIGKILL, and a detached run writes a log line that says it escalated.
On a host that does not serve memory it prints an info line and does nothing.
It cannot be combined with `--gc`, `--all`, or `--probe-mcp`: `llmenv doctor` refuses the call and names the conflict
(changed in v3.15.0).

Validate adapter wiring and configuration. By default runs checks only for the
active context (active bundles, active MCP servers, etc.). Checks:

- config parsing
- cache directory writability
- git connectivity
- orphans — scopes/tags/bundles/MCP/plugins that can never activate, a memory
  `server_host` missing from `host:`, unknown fields in project markers, and a
  network scope whose `match` sets none of `gateway_mac`, `ssid`, or `cidr` (added in v3.8.0;
  before v3.12.0 it also flagged a scope with only `ssid` or `cidr`, which were not evaluated)
- network scopes (added in v3.12.0) — when a scope matches on `ssid`, doctor reads the Wi-Fi
  SSID and warns when the platform hides it (macOS 15 prints `<redacted>`), because such a
  scope never matches there. See [Network match fields](configuration.md#network-match-fields)
- cleartext MCP URLs (added in v3.12.0) — warns when the hostname of an `http://` MCP URL
  resolves to a public address. See [MCP](mcp.md)
- session-log path (added in v3.14.0) — when the file sink is on, or `session_log.file.path` is set, checks the path.
  It warns when the path is a symlink, a FIFO, a socket, a device, or a folder, because the sink cannot append to it.
  It also warns when the file does not exist yet and the nearest existing folder above it is not writable.
  See [`session_log:`](configuration.md#session_log)
- hook commands (added in v3.14.0) — warns when hook commands name a binary in a cargo `target`
  folder or a temp folder, or a binary that was removed after it started.
  It reads the program of each llmenv hook from the rendered Claude Code `settings.json`, so an old
  render that names another binary is found, and a program that is not an absolute path is a
  warning. A hook command whose program cannot be read is named. It then checks the running
  binary, which the next export writes into the hooks of every engine.
  It also reports a binary path that cannot be named in a hook command
- lifecycle hooks (added in v3.11.0) — lists which lifecycle events
  (`session_start`, `session_end`, `post_model_switch`, `permission_request`, `permission_denied`,
  `turn_start`, `post_tool_batch`,
  `post_tool_use_failure`, `subagent_start`, `stop`) are wired for
  `claude_code` in the active scope, and for any that aren't, what would enable
  them. `session_start`/`session_end`/`post_model_switch`/`permission_request`/`permission_denied`
  are always registered; `turn_start` needs
  a memory backend, and the three adaptive recall events (added in v3.12.0)
  also need `adaptive_recall` on;
  `stop` needs session logging or `features.task_tracker`.
  `turn_start`'s gate is read straight from the generator; the others are
  derived separately and held in step by a test that renders `settings.json`
  for each combination and fails if the report disagrees.
- instruction size (added in v3.12.0) — measures the text Claude Code loads into
  every session: `CLAUDE.md` plus every rule file without a `paths:` filter.
  Doctor prints the total, the `CLAUDE.md` size, and the five largest
  contributors by bundle. It warns when one file is over 40,000 characters or
  the total is over 80,000. The 40,000 figure is the floor of Claude Code's
  per-file notice. Claude Code does not document the combined limit, so 80,000
  is an estimate and the warning says so. Rules with a `paths:` list load only
  on matching files and are counted by number, not size. Doctor measures the
  merged config, which is what the next `llmenv regenerate` writes. Fix a large
  file in its source bundle, not in the generated copy.
- MCP text limits (added in v3.12.0) — Claude Code cuts each MCP tool description and each
  server's `initialize` instructions to 2,048 characters, and the cut is silent.
  Doctor asks each HTTP server for its instructions and tool list (`initialize` and `tools/list`
  only, never a tool call) and warns for each item over the limit.
  `CLAUDE_CODE_MAX_MCP_DESCRIPTION_LENGTH` changes the limit; doctor reads it from the
  environment or `native.claude_code.env`.
  A server that does not answer in 5 seconds is reported as "not measured", not as a warning.
  Doctor does not start stdio servers unless you pass `--probe-mcp`, because starting one can
  have side effects. SSE servers are not probed.
  The fix belongs to the server's owner, because llmenv does not change a server's text.
- dependent-tool versions (added in v3.11.0) — reports the installed version of
  the external tools llmenv wires in but doesn't ship (`icm`,
  `codebase-memory-mcp`) and how to update each. `icm upgrade --apply` installs
  its own update; `codebase-memory-mcp update` only prints the install command
  for your machine, so llmenv reports it rather than claiming it updates
  anything. Offline by design: no "an update is available" claim is made, since
  checking would mean a network round trip per tool on every run. Tools that
  aren't installed are skipped — the tool-availability checks above already
  report those. (added in v3.11.2) A `codebase-memory-mcp` older than 0.12.0
  gets a warning: that release fixes a database corruption on large indexes, a
  startup settings race, and Git commands that inherit `GIT_DIR` from hooks
  (changed in v3.13.0, floor raised from 0.11.0). The first index after
  upgrading rebuilds each project once.
- dead `native_<feature>.<engine>` keys (added in v3.8.0) — warns when a key in
  `native_permissions`, `native_hooks`, `native_plugins`, `native_mcp`,
  `native_model_providers`, or `native` names no registered engine (a typo), or
  names an engine whose adapter never reads that map (e.g.
  `native_model_providers.claude_code`, `native_hooks.opencode`). Either way the
  block parses and merges but is never rendered. Checked against the merged
  config, so bundle-contributed keys are covered. `llmenv export` and
  `llmenv regenerate` warn about the same thing, as does
  `llmenv check-stale --auto-fix` (since v3.10.0 — it re-materializes too, but
  didn't run this check before then, #1075), and `llmenv validate` fails on an
  unknown engine id. See
  [Engines](engines.md#engine-keys-are-validated).
- Claude-only permission patterns under opencode (added in v3.8.0) — warns when a
  `capabilities.permissions` pattern uses Claude Code's colon-prefix syntax
  (a trailing `:*` command prefix like `git commit:*`, or a `domain:`/`url:`
  field filter) while opencode is also installed and enabled. opencode matches a
  pattern as a plain glob, so the rule never applies there. A dead `deny` is
  called out specially: it fails open, so the thing it was written to block
  isn't blocked. Use a space-separated pattern (`git commit *`) for a rule both
  engines honour, or move the Claude-only form to
  `native_permissions.claude_code`. `llmenv export` and `llmenv regenerate`
  report this too, as does `llmenv check-stale --auto-fix` since v3.10.0
  (#1075).
- legacy shell tools without their recommended replacement (added in v3.8.0) —
  warns when `capabilities.permissions.allow` grants `grep`/`find` without also
  granting `rg`/`fd`, the replacements this project's own bundled rules
  recommend — a nudge toward `capabilities.permissions.preset: safe-readonly`
  even without adopting it. `doctor`-only: unlike the two checks above, an
  `allow`d legacy tool with no replacement is working config, not something
  silently dropped, so `export`/`regenerate` (sourced on every shell prompt)
  don't report it. See
  [Configuration](configuration.md#capabilities).
- glob-shaped hook matchers — warns when a `hook.matcher` looks like a
  file-extension glob (e.g. `*.rs`, `.py`) instead of a tool-name pattern;
  Claude Code matches `hook.matcher` against tool name only, never file path,
  so such a matcher silently never fires. Use a `scope.content` glob to gate
  the hook's bundle by file type instead.
- token-efficiency settings — warns when `BASH_MAX_OUTPUT_LENGTH`,
  `MAX_MCP_OUTPUT_TOKENS`, and `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` are not set.
  `CLAUDE_AUTOCOMPACT_PCT_OVERRIDE` must be a whole number from 1 to 100, and doctor warns
  above 70 because PreCompact hooks then have too little room to run (changed in v3.12.0).
  The autocompact check reads `native.claude_code` `autoCompactEnabled` and `autoCompactWindow` too
  (changed in v3.12.0): with `autoCompactEnabled: false` it reports info and
  recommends nothing, and with a window set it names the window the percentage
  applies to. A `bashOutputMaxChars` setting replaces the `BASH_MAX_OUTPUT_LENGTH` check, because
  Claude Code ignores the variable while the setting is set. The prompt-cache check reads
  `CLAUDE_CODE_PROMPT_CACHE_TTL` first, then `ENABLE_PROMPT_CACHING_1H`, and prints info, not a
  warning, when neither is set, because subscription plans get the 1-hour TTL without a variable
  (changed in v3.12.0; details in
  [Troubleshooting](troubleshooting.md#doctor-warns-about-retired-claude-code-settings)). It reports (info) whether
  `CLAUDE_CODE_SUBAGENT_MODEL` is set; and checks whether a context-mode MCP
  server is registered
- retired Claude Code settings (added in v3.12.0) — reads the rendered `settings.json` and `.claude.json`
  in the folder that `CLAUDE_CONFIG_DIR` names, and prints a `Retired Claude Code settings:` section for
  each retired settings key, environment variable, permission tool, or MCP server type.
  It skips the check, and says so, when `CLAUDE_CONFIG_DIR` is not an llmenv folder.
  It only warns. See
  [Troubleshooting](troubleshooting.md#doctor-warns-about-retired-claude-code-settings).
- task tracker instructions (added in v3.12.0) — with `features.task_tracker.enabled`, prints a
  `Task tracker instructions:` section. It warns about each paragraph of `CLAUDE.md` or of a rule
  that says the engine task tools are blocked, or that forbids `llmenv task`, and names the bundle or rule file.
  A paragraph that says the tools are redirected is not a hit. The check is a word match, so it can miss
  an unusual wording. See [Core task rules](#core-task-rules-added-in-v3120).
- MCP servers (added in v3.12.0) — sends each managed server (the memory server and
  `codebase-memory-mcp`) an MCP `initialize` with a 5 second limit, and prints one line for each.
  A server that is down gets the reason and the fix. Nothing prints when the scope has no managed server.
  See [Session-start health check](mcp.md#session-start-health-check-added-in-v3120).
- ICM server version (added in v3.12.0) — on the host that serves memory, reads the version of the local
  `icm` binary and warns below 0.10.60, below 0.10.64, (changed in v3.13.0) below 0.11.3, and
  (changed in v3.14.0) below 0.11.5. On a memory client the version is unknown, and
  doctor says to run `icm --version` on the server host. See
  [Troubleshooting](troubleshooting.md#memory-backend-issues).
- codebase-memory index (added in v3.12.0) — with one active `features.codebase_memory` entry, reports the
  result of the last index of this project: the finish time, a warning with the log path when the index
  failed, and a warning with the numbers and the `mem_budget_mb` to set when it stopped at the memory
  budget. It then lists the roots that `codebase-memory-mcp` may index, and warns about a root that
  llmenv wants and the server lacks, or about an `allowed_roots` entry that cannot expand or is not a folder.
  With two or more active entries it says that no index runs. See
  [MCP & Memory](mcp.md#codebase-memory-codebase_memory).
- background work (added in v3.12.0) — prints a `Background work:` section with one line for each
  checkpoint of a detached job that did not finish. A stale checkpoint is a warning. See
  [Troubleshooting](troubleshooting.md#background-work-that-did-not-finish).
- memory recall (added in v3.13.0) — prints a `Memory recall:` section from the
  outcome of the last 200 adaptive recall calls, which the hooks keep in
  `recall_health.json` in the state dir. It makes no network call. It warns when
  more than 20% of the calls failed, and reports the memory server as stuck when
  the last 10 calls all failed. Each line gives the age of the newest call. A stuck
  result with no call in the last day is info only, because the server may be fixed
  since. (changed in v3.15.0) A failing-often result with no call in the last day is
  info only too. A ring file that is not valid is replaced by the next hook, and the agent is
  told. See [Adaptive recall](mcp.md#adaptive-recall-added-in-v3120).
- cached OAuth credential (added in v3.8.0) — reports whether a token is cached
  in the durable state dir, and warns when the cached token has expired. See
  [Inherited Claude Code state](configuration.md#oauth-credential-inheritance).
- Codex-specific diagnostics (added in v4.0.0), shown only when Codex is an
  installed adapter: whether the Codex permission profile
  ([Permissions](engines.md#permissions)) will render or was refused (and why),
  any MCP server using a transport Codex can't speak (SSE), and whether an
  already-materialized `config.toml` is valid TOML — all without requiring an
  `export`/`regenerate` run first.

- `--all` runs the full orphan analysis across the entire config (all bundles and
  scopes, not just active ones).
- `--gc` (deprecated in v3.13.0; use [`llmenv clean`](#clean)) runs the age-based sweeps of `llmenv clean` after the diagnostics.
  It does not remove the stale cache folders that `clean` removes first.
  It prints `llmenv doctor --gc is deprecated; use llmenv clean` before the sweeps.
  `doctor` without `--gc` removes nothing.
- `--probe-mcp` (added in v3.12.0) also starts the stdio MCP servers, to measure their text for the
  MCP text limits check. Starting a server can have side effects, so doctor does it only on request.
- `--restart-memory-proxy` (added in v3.12.0) replaces the checks; see above.
- `--replay-jobs` (added in v3.15.0) replaces the checks.
  It sets the attempt count of each background job that gave up back to zero, so the next session starts run it again.
  See [Troubleshooting](troubleshooting.md#background-work-that-did-not-finish).

## Deprecated commands

The following top-level listing commands are hidden shims that print a
deprecation warning and delegate to `status <subcommand>`. Use the
`status` equivalents directly:

| Deprecated | Replacement |
| --- | --- |
| `llmenv scope-ls` | `llmenv status scopes` |
| `llmenv tag-ls` | `llmenv status tags` |
| `llmenv bundle-ls` | `llmenv status bundles` |
| `llmenv mcp-ls` | `llmenv status mcps` |
| `llmenv marketplace-ls` | `llmenv status marketplaces` |
| `llmenv plugin-ls` | `llmenv status plugins` |

### `prune`

(deprecated in v3.13.0) Use [`llmenv clean`](#clean).
`llmenv prune` takes the same flags as `clean` and runs all of `clean`, the age-based sweeps included.
It prints `llmenv prune is deprecated; use llmenv clean` first.

### `doctor --gc`

(deprecated in v3.13.0) Use [`llmenv clean`](#clean).
`llmenv doctor --gc` keeps the sweeps it ran before, and prints `llmenv doctor --gc is deprecated; use llmenv clean`.
Like `clean`, it exits non-zero when a sweep item could not be removed or an error made it skip a sweep.
