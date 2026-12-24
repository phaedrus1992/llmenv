# llmenv

[![CI](https://github.com/phaedrus1992/llmenv/actions/workflows/ci.yml/badge.svg)](https://github.com/phaedrus1992/llmenv/actions/workflows/ci.yml) <!-- markdownlint-disable-line MD013 -->
[![coverage](https://github.com/phaedrus1992/llmenv/actions/workflows/coverage.yml/badge.svg)](https://github.com/phaedrus1992/llmenv/actions/workflows/coverage.yml) <!-- markdownlint-disable-line MD013 -->
[![docs](https://img.shields.io/badge/docs-phaedrus1992.github.io%2Fllmenv-blue)](https://phaedrus1992.github.io/llmenv/) <!-- markdownlint-disable-line MD013 -->
[![Discord](https://img.shields.io/discord/1327438504941457480?logo=discord&label=Discord)](https://discord.gg/HvQrGAaGAS) <!-- markdownlint-disable-line MD013 -->

A universal, composable environment for AI coding agents.

**llmenv** is `direnv` for Claude Code and other AI tools. As you move between
networks, hosts, users, and projects, it detects the current context, selects
the matching configuration, materializes it into an agent-native config
directory, and points the agent at it — all from a shell hook that runs on every
prompt.

## Why

A single global agent config can't express "use the office MCP server only at
work", "load these plugins only in this repo", or "share memory across every
project tagged `rust`". llmenv lets you declare configuration once, attach it to
**scopes** via **tags**, and have the right slice activate automatically.

## Install

See [Getting Started — Install](https://phaedrus1992.github.io/llmenv/docs/getting-started#1-install)
for complete instructions (Homebrew, Cargo, from source).

## Quick start

```bash
llmenv init                       # write a template ~/.config/llmenv/config.yaml
eval "$(llmenv hook zsh)"         # add this line to ~/.zshrc (or: llmenv hook bash)
llmenv doctor                     # validate config + adapter wiring
```

Edit `~/.config/llmenv/config.yaml` to add scopes and bundles, then drop a
`.llmenv.yaml` marker into any project directory to give that project its own
tags. The shell hook re-evaluates on every prompt, so the active environment
follows you between networks and repos.

See [Getting Started](https://phaedrus1992.github.io/llmenv/docs/getting-started) for the full first-run walkthrough.

## Concepts

llmenv resolves your environment through a fixed pipeline:

```text
scopes → tags → bundles → materialize → adapter emit
```

**Scopes** describe where you are (`network`, `host`, `user`, `project`); each
contributes **tags** to the active set; **bundles**, MCP servers, plugins, and
the memory backend fire on matching tags; llmenv **materializes** the result into
a content-hashed config directory; and an **adapter** renders it into an agent's
native shape and exports the env vars that point the agent at it.

When scopes of different kinds set conflicting scalar values, precedence runs
**network → host → user → project** (project wins). See
[Concepts](https://phaedrus1992.github.io/llmenv/docs/concepts) for the full pipeline, precedence rules, and
the marker-based project scope.

## Example

`~/.config/llmenv/config.yaml`:

```yaml
cache:
  cache_dir: "~/.cache/llmenv"

scope:
  network:
    - id: office
      match: { gateway_mac: "aa:bb:cc:dd:ee:ff" }
      tags: [office]
  host:
    - id: workstation
      match: { hostname: "work-mbp" }
      tags: [workstation]
  user:
    - id: me
      match: { user: "alice" }
      tags: [me]

bundle:
  - name: base
    when: [me]
  - name: office-config
    when: [office]
```

A project marker, `~/code/myapp/.llmenv.yaml`:

```yaml
id: myapp
name: MyApp
description: "Customer-facing API"
tags: [myapp, rust]
enable_bundles: [base]      # force-enable a bundle regardless of tags
```

On the office network, the `office` and `me` tags are active; inside
`~/code/myapp`, `myapp` and `rust` join them. The matching bundles, MCP servers,
and plugins activate automatically.

## Commands

| Command | Purpose |
| ------- | ------- |
| `llmenv init [PATH] [--repo URL]` | Write a template config |
| `llmenv setup` | Interactive setup wizard (auth + settings import) |
| `llmenv export [--scope ID] [--tag TAG] [--compress]` | Print `export` lines for the current scope (used by hook) |
| `llmenv regenerate` | Re-materialize config without emitting shell variables |
| `llmenv hook <zsh\|bash>` | Print shell integration code |
| `llmenv status [scopes\|tags\|bundles\|mcps\|plugins\|marketplaces]` | Show active scopes, tags, and config status |
| `llmenv context [--bundle NAME] [--why]` | Show the resolved environment and active scopes in detail |
| `llmenv validate` | Check config for structural issues |
| `llmenv edit [BUNDLE-NAME]` | Open config (or a bundle file) in `$EDITOR` |
| `llmenv completions <bash\|zsh\|fish> [--install]` | Generate (or install) shell completion scripts |
| `llmenv plugin-sync` | Clone/fast-forward plugin marketplaces into the cache |
| `llmenv login [--global]` | Capture and cache Claude Code auth credentials |
| `llmenv upgrade [--check] [--track beta\|release]` | Self-upgrade from the latest GitHub release |
| `llmenv memory stats\|list\|diff\|prune` | Inspect ICM memory state |
| `llmenv check-stale [--auto-fix]` | Warn if the running agent's config has drifted |
| `llmenv clean [--all] [--older-than DUR] [--dry-run] [--plugin-cache]` | Remove stale cache and state files |
| `llmenv doctor [--all] [--probe-mcp] [--restart-memory-proxy]` | Validate wiring (and more) |
| `llmenv task <subcommand>` | Track tasks in a session that survives `/clear` and `/compact` |
| `llmenv sync` | Sync the config with GitHub (git add, commit, push) |

Every command accepts `--color <auto\|always\|never>`. Run `llmenv <command> --help`
for full flag details. Per-command reference: [Commands](https://phaedrus1992.github.io/llmenv/docs/commands).

## Introspection environment variables

`llmenv export` emits these so the agent (and your shell) can see the resolved
context:

| Variable | Format | Meaning |
| ------- | ------ | ------- |
| `LLMENV_ACTIVE_SCOPES` | `kind:id,kind:id,…` | Every matched scope, prefixed by kind |
| `LLMENV_ACTIVE_TAGS` | `tag,tag,…` (sorted) | The active tag set |
| `LLMENV_ACTIVE_BUNDLES` | `name,name,…` | Bundles that fired, in declaration order |
| `LLMENV_ACTIVE_PROJECT` | scope id | Deepest matched project (omitted if none) |
| `LLMENV_PROJECT_ROOT` | absolute path | Directory of the deepest `.llmenv.yaml` (omitted if none) |
| `LLMENV_ICM_CONTEXT` | text chunk | Active tags/bundles encoded for tag-scoped memory retrieval |

See [MCP & Memory](https://phaedrus1992.github.io/llmenv/docs/mcp) for the `LLMENV_ICM_CONTEXT` contract.

## Supported agents

llmenv emits agent-native config through pluggable adapters. Three adapters ship:
**Claude Code** (`CLAUDE.md`, `settings.json`, `.claude.json`
`mcpServers`, hooks, permissions, plugins), **opencode**, and **Crush**. Each
adapter runs only when its binary is on `PATH`. The capability model is engine-neutral, with a
per-engine `native` escape hatch for keys that have no portable equivalent — see
[Engines](https://phaedrus1992.github.io/llmenv/docs/engines).

## Documentation

Full documentation at **<https://phaedrus1992.github.io/llmenv/>**.

## Development

Install the git hooks so the same checks CI enforces run locally:

```bash
prek install --hook-type pre-commit --hook-type pre-push
```

- `cargo fmt --check` runs on every commit (fast).
- `shfmt` and `shellcheck` run on every commit that touches a shell script.
  They need both tools on your path, and the style is in the `[*.sh]` section of `.editorconfig`.
  Run `scripts/shell-lint.sh` to check every tracked script.
- The changelog sync check runs on every push.

Clippy, `cargo hawk`, the tests, and `cargo deny` run in CI, on each pull request and on each push to a release branch.
To run them by hand:

```bash
cargo clippy --all-features --tests -- -D warnings
bash scripts/hawk-check.sh -D warnings
cargo nextest run --workspace --profile ci
cargo deny check
```

`cargo hawk` needs its own install, and you install it again after each Rust stable update:

```bash
rustup component add rust-src rustc-dev llvm-tools-preview
RUSTC_BOOTSTRAP=1 cargo install --locked cargo-hawk
```

Install `prek` from <https://github.com/j178/prek> if you don't have it.

### Faster local builds (optional)

CI's `hawk` job uses [`sccache`](https://github.com/mozilla/sccache) (a compiler
cache) to speed up its `cargo` build — measured to help there since that job has no
other build cache. `test`'s existing `target/` cache already makes most of its
builds near-instant, so adding sccache there measurably made it *slower* (extra
per-invocation overhead with nothing left to cache) and it was dropped from that
job. Both `sccache` and the [`mold`](https://github.com/rui314/mold) linker are
still worth trying for local development, where the tradeoffs differ (no
persistent `target/` cache across a `cargo clean` or a toolchain switch) — set
them up once per machine:

```bash
# sccache (all platforms)
cargo install sccache --locked   # or: brew install sccache
export RUSTC_WRAPPER=sccache     # add to your shell profile to make it stick
```

```bash
# Linux: install mold from your distro's package manager, then point cargo at it
sudo apt-get install mold        # Debian/Ubuntu; other distros ship it too
export RUSTFLAGS="-C link-arg=-fuse-ld=mold"
```

```bash
# macOS: mold doesn't support macOS; use lld instead
brew install lld
export RUSTFLAGS="-C link-arg=-fuse-ld=$(brew --prefix lld)/bin/ld64.lld"
```

Both env vars only affect `cargo`/`rustc` invocations — nothing else changes on
your system. Skip either one if you'd rather not install the tool.

## Contributing

Agent instructions for this repo are in AGENTS.md; Claude Code 2.1.277 or later reads it directly.

## Releases

llmenv follows [Semantic Versioning](https://semver.org/) and a
[Keep a Changelog](https://keepachangelog.com/) changelog. A version exists only
once it is git-tagged — see the [changelog](https://phaedrus1992.github.io/llmenv/docs/changelog) and the
[releases page](https://github.com/phaedrus1992/llmenv/releases) for what has
shipped.

## License

llmenv is dual-licensed under either [Apache-2.0](LICENSE-APACHE) or
[MIT](LICENSE-MIT), at your option (`MIT OR Apache-2.0`).

Binary distributions statically link third-party crates whose licenses require
attribution; their notices are reproduced in
[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) (a generated artifact). See
[Licensing & attribution](https://phaedrus1992.github.io/llmenv/docs/licensing) for the attribution and compatibility
policy and how to regenerate the notices.
