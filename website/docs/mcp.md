<!-- markdownlint-disable MD013 -->

# MCP Servers and the Memory Backend

llmenv treats MCP (Model Context Protocol) servers as a first-class config
concept. Servers are declared once under `mcp:`, attached to scopes via tags
(the same selection model as bundles), and rendered by each adapter into its
agent-native config (for Claude Code: upserted into `mcpServers` in `.claude.json`).

llmenv's own memory backend is configured separately under `memory:`. It is a
single networked service, not a generic MCP entry — its implementation (ICM,
Infinite Context Memory) is deliberately hidden behind the `memory:` vocabulary.

For the config-field reference, see
[Configuration → `mcp:`](configuration.md#mcp) and
[`memory:`](configuration.md#featuresmemory). This page covers the runtime model: the
selection mechanism, the memory topology, the security model, and the
tag-scoped-memory env var contract.

## Selection model

Every `mcp` entry carries `tags`. A server is included in the materialized
output when **any** of its tags is present in the active tag set for the current
environment — identical to how `bundle` entries fire. Scopes (network/host/
user/project) emit the tags; the intersection decides what is active.

```yaml
mcp:
  - name: playwright
    when: [base]            # active whenever the `base` tag is
    command: npx
    args: ["-y", "@playwright/mcp@latest"]
```

## Server kinds

A static server is either **stdio** (a local launch command) or **remote**
(an HTTP/SSE URL):

```yaml
mcp:
  - name: playwright
    when: [base]
    type: stdio             # default
    command: npx
    args: ["-y", "@playwright/mcp@latest"]
    env:
      DISPLAY: ":0"

  - name: weather
    when: [base]
    type: http              # http | sse
    url: "https://weather.example.com/mcp"
```

(changed in v3.15.0) A server key that the transport does not use is an error.
A `stdio` server cannot have a `url`.
An `http` or `sse` server cannot have a `command`, `args`, or `env`.
Before, the adapters dropped these keys without a word.
`llmenv validate` names the server and the key, and the config does not load until you remove it or change the type.

## Memory backend (`memory:`)

(added in v1.0.0)

The memory backend is a single service that one host runs locally while every
host — including the one running it — reaches over the network. The daemon
(`icm serve`) is stdio-only, so on the server host llmenv wraps it in
`mcp-proxy` to expose it on a TCP port; agents everywhere connect to that port.

- On the **designated server host**, llmenv launches a local `mcp-proxy` bound
  to `<listen_host>:<port>` that bridges the stdio daemon onto the network.
  `listen_host` defaults to `127.0.0.1` (loopback), so set `listen_host: 0.0.0.0`
  (or one interface address) for agents on other hosts to connect.
- **Every agent**, on every host, is configured with a **remote** client
  pointed at the server host's address: `http://<addr>:<port>`.

The server host needs [`mcp-proxy`](https://github.com/sparfenyuk/mcp-proxy)
available — it's the stdio↔network bridge that exposes the `icm serve` daemon on
a TCP port. llmenv resolves it one of two ways:

- if `mcp-proxy` is on `PATH`, it's run directly (e.g. `uv tool install
  mcp-proxy`, `pipx install mcp-proxy`, or any install that lands it on `PATH`);
- otherwise llmenv runs it on demand via [`uvx`](https://docs.astral.sh/uv/)
  (`uvx mcp-proxy`), which fetches and caches it without a persistent install.

So the server host needs **either** `mcp-proxy` **or** `uvx` installed. If
neither is present, `llmenv export` prints a warning that tells you to install
one, and the proxy does not start. Client hosts need neither — they only open an
HTTP connection to the server.

(changed in v3.12.0) llmenv starts `mcp-proxy` and `icm serve` in the
filesystem root, `/`. ICM takes two defaults from its working directory:

- Since ICM 0.10.64, `icm serve` with no `ICM_DB` and no global `[store].path`
  opens `<git root>/.icm/memories.db` of its working directory. `/` has no git
  root, so the served store is the one your own ICM configuration names,
  wherever `llmenv export` first started the proxy. To pick the database, set
  `ICM_DB` or `[store].path` in ICM's config.
- An `icm_memory_recall` or `icm_wake_up` call with no `project` argument is
  filtered to the project that ICM names after its working directory. `/` gives
  no name, so such a call searches all projects, the same as `project: ""`.
  llmenv's own hooks always send `project`; this default applies to an agent
  that calls the ICM tools directly.

If `/.git` exists, or `ICM_DB` is a relative path, llmenv refuses to start the
proxy, because ICM would treat `/` as a repository or open the database in `/`.
llmenv also removes `GIT_DIR`, `GIT_WORK_TREE`, and the other git location
variables from the environment of `icm serve`, so an inherited value cannot point
ICM at a repository. This applies only to the `icm serve` that llmenv starts; an
ICM server that you run yourself keeps the defaults of its own working
directory.

The server host's address comes from the top-level `host:` table:

```yaml
host:
  fixed:
    addr: "fixed.local"      # IP or resolvable hostname

features:
  memory:
    - server_host: fixed     # key into the `host:` table
      port: 7878
      listen_host: 0.0.0.0   # default 127.0.0.1; needed for other hosts to connect
      when: [base]           # activates the backend (same model as bundles)
      default_topics: ["context-{project}", preferences]
```

(changed in v3.12.1) A server host that resolves to several addresses, such as a `.local` mDNS name that also advertises `fe80::` link-local addresses, is accepted.
llmenv drops the link-local addresses, connects only to the others, and fails only when no other address is left.
Before v3.12.1 any link-local address made the SessionStart health check report memory as dead.

MCP HTTP requests ignore proxy environment variables (changed after v3.12.2).
A proxy resolves the host itself, so it would send a request to a private address outside llmenv's address check.
An MCP server that is reachable only through a proxy is not supported.
(added in v3.13.0) When `HTTPS_PROXY`, `HTTP_PROXY`, or `ALL_PROXY` (in either case) is set and llmenv cannot connect to or send to the MCP server, the error names the variable and links here.
The request and its cause come first, so the cause is not a bare timeout.
The umans usage fetch of the throttle feature skips proxies too, and its errors carry the same note.

### Tool search and the ICM tools (added in v3.12.0)

Claude Code defers the tools of an MCP server behind tool search:
before the model can call a deferred tool, it must call `ToolSearch`.
The instructions tell the model to use the `icm_*` tools on most prompts,
so llmenv renders `alwaysLoad: true` for the ICM server by default, and its tools arrive with the prompt.
Set `always_load: false` on the `features.memory` entry to defer them again.
A server in `mcp:` takes the same field; see [`mcp:`](configuration.md#mcp).
Only Claude Code has `alwaysLoad`. opencode and Crush ignore the field.

### How the topology is resolved

1. Scopes are evaluated against the current environment; the active host-scope
   ids and the active tag set are computed.
2. If any of `memory.when` is active, the backend is selected: every agent gets
   a remote client at `http://<addr>:<port>` built from the host-table address.
3. If this host matches `server_host` (its id is among the matched host scopes),
   the CLI also launches the local `mcp-proxy` bound to `<listen_host>:<port>`.
   (changed in v3.12.0) The `memory:` entry can come from `config.yaml` or
   from a firing bundle's `bundle.yaml`; `llmenv export` reads the same merged
   list that the hooks use.

### Proxy lifecycle on the server host

(added in v3.8.0)

Every `llmenv export` on the server host checks that the proxy is up, so the
check runs on each shell prompt and has to be both cheap and correct about what
"up" means.

**The port decides whether the proxy is running.** llmenv opens a TCP connection
to the bind address; if something answers, the proxy is up and nothing is
started. The pidfile at `$XDG_STATE_HOME/llmenv/mcp-proxy.pid` records *which*
process to signal — it is never treated as evidence that the proxy is alive. A
missing or stale pidfile alongside a live proxy therefore doesn't cause a second
one to be launched, and a pidfile naming a process that is no longer running is
cleared rather than left to mislead.

**A freshly spawned proxy is polled, not slept on.** llmenv waits up to 5 s for
the new process to open its socket, checking every 50 ms, so a fast start returns
immediately and a slow one still succeeds. The budget is sized for the `uvx`
path, which pays uv's resolve cost on top of interpreter startup (~2 s, more on a
cold cache) — the direct `PATH` install binds in well under a second. If the
proxy exits before binding, that's reported at once instead of waiting the budget
out.

**A spawn is guarded by a lockfile** next to the pidfile, so several shells
redrawing their prompts at once start one proxy rather than one each. The
lockfile records the pid that holds it and when that process started. If that
process is gone — killed with `^C` mid-start, say — the next export reclaims the
lock instead of failing against it. It also reclaims the lock when the pid now
names a process that started later, such as after a reboot (added in v3.14.0).
An llmenv from before v3.14.0 reads this lock as one with no holder and reclaims it, so do not run two versions of llmenv against one state folder at the same time.

**`listen_host` may be IPv6.** llmenv brackets it when building the bind address
(`::1` and port 9092 become `[::1]:9092`), which is what both `mcp-proxy` and the
liveness probe expect. Write the plain address in config; don't bracket it
yourself.

**The proxy's stderr is kept**, at `$XDG_STATE_HOME/llmenv/mcp-proxy.log`
(owner-readable only, and llmenv refuses to write through a symlink or FIFO left
at that path). It rotates to `mcp-proxy.log.1` once it passes 1 MiB, keeping one
generation of history. When the proxy fails to start, llmenv quotes the last
lines of that log in the warning, which is usually enough to see the cause
directly:

```text
warning: failed to ensure mcp-proxy running: mcp-proxy (pid 32097) exited
(exit status: 1) before binding to 0.0.0.0:9092; last lines of
/Users/you/.local/state/llmenv/mcp-proxy.log:
  Traceback (most recent call last):
  ImportError: cannot import name 'request_ctx' from 'mcp.server.lowlevel.server'
```

A failure here is a warning, not an error: `llmenv export` still emits its
environment variables so the shell hook keeps working without the memory backend.

**Each start is attributed** (added in v3.12.0).
Every time llmenv starts the proxy, it appends one line to `mcp-proxy.log`.
The line names the new pid, the time, the pid, session, and process group of the process that started it, and whether that process had a terminal.
The `source=` field says which llmenv path started the proxy: `export` (a shell prompt), `session-start` (the session-start health check), or `restart` (the command below).
Use the line to find what started a proxy that later stopped without a reason.

**Restart the proxy with llmenv, not with `pkill`** (added in v3.12.0).
`llmenv doctor --restart-memory-proxy` sends SIGTERM to the one process that the pidfile names, waits up to 5 seconds for it to exit, and starts a new proxy.
It first checks that the command line of that process is an `mcp-proxy` for `icm serve`, so a reused pid is never signaled.
`pkill -f mcp-proxy` stops the proxy of every session on the machine, so do not use it.
When the pid in the pidfile belongs to another user, llmenv does not signal it and reports that (added in v3.14.0).
The command fails with the fix when the old proxy does not exit, when the pid is another program, or when a process that llmenv does not track holds the port.

### Placing a host on a network manually

Network auto-detection (by gateway MAC, CIDR, or SSID) doesn't always work — a VPN, a
captive network, or an unrecognized gateway can all leave the network scope
unmatched, so the memory tag never activates and clients can't find the server.

Because the memory backend activates on **any** active tag, you can attach its
tag to a **host scope** instead of relying on the network scope. A host scope
matches by hostname (always reliable) and can emit the same tag the network
scope would have:

```yaml
scope:
  network:
    - id: home
      match: { gateway_mac: "aa:bb:cc:dd:ee:ff" }
      tags: [home]            # fires when the gateway is detected
  host:
    - id: laptop
      match: { hostname: laptop }
      tags: [home]            # always fires on this host — manual fallback

features:
  memory:
    - server_host: fixed
      port: 7878
      when: [home]           # active via either route
```

With this, `laptop` always emits `home`, so its agents always get the memory
client URL — even when the network can't be auto-detected. The host that
matches `server_host` additionally launches the local proxy.

## Codebase memory (`codebase_memory:`)

(added in v3.6.0)

[codebase-memory-mcp](https://github.com/DeusData/codebase-memory-mcp) is a
local code-intelligence MCP server — a knowledge graph of a codebase's
functions, classes, and call chains. Unlike the memory backend above, it has
**no remote-serve mode**: it always runs as a local stdio process per
project, so `features.codebase_memory:` entries carry no `server_host`/`port`
— just activation tags and an optional index-path override.

```yaml
features:
  codebase_memory:
    - when: [my-project]
      index_path: null   # optional; unset defers to codebase-memory-mcp's own default
```

(changed in v3.11.1) llmenv sets environment variables for the launched
server only when there's something explicit to set:

- `CBM_CACHE_DIR` — set to `index_path` when configured; otherwise left
  unset so `codebase-memory-mcp` falls back to its own default cache
  location
- `CBM_ALLOWED_ROOT` — no longer set at all. Earlier versions pinned this to
  the current working directory so `index_repository` couldn't be steered
  outside the intended project; llmenv no longer imposes that restriction —
  restricting the tool's scope is now the end user's call, made directly
  through `codebase-memory-mcp`'s own config, not llmenv's default. See
  [Configuration reference](./configuration.md#featurescodebase_memory) for
  the full detail on this change.

(added in v3.12.0) `mem_budget_mb` sets `CBM_MEM_BUDGET_MB` for both the server and the
SessionStart index, so the two agree:

```yaml
features:
  codebase_memory:
    - when: [my-project]
      mem_budget_mb: 4096
```

codebase-memory-mcp stops an index that goes over its budget, keeps the previous index, and
reports the numbers.
llmenv saves that result for each project next to `index.log`, in `index-result-<key>.json`.
`llmenv doctor` reads it and prints one line:

- `last index finished <time>` when the index worked
- a warning with the budget, the peak, and the `mem_budget_mb` to set, when the index stopped at the
  budget
- a warning with the status, the reason, and the log path, when it failed another way
- `no index result for this project yet` before the first run

The time is in UTC.
(added in v3.12.0; changed in v3.13.0) codebase-memory-mcp indexes only the roots in its `allowed_roots` file, once any root is recorded.
An empty file means it indexes any path.
llmenv never records a root.
You record one yourself with the command that `llmenv doctor` prints:

```sh
CBM_CACHE_DIR=<cache dir> codebase-memory-mcp allow-root <path>
```

The roots are the entries of `allowed_roots`, and nothing else.
The project root, the llmenv folders, and the code-explorer cache are not roots unless you list them.

```yaml
features:
  codebase_memory:
    - when: [my-project]
      allowed_roots:
        - ~/git
        - $WORK_DIR/repos
```

`~` and `$VAR` expand at session start.
An entry with an unset variable is dropped.
A relative entry or a `~user` entry is rejected by `llmenv validate`.
llmenv warns about a configured entry that is not a folder.
The SessionStart notice and `llmenv doctor` list the recorded roots.
(changed in v3.13.0) When no root is recorded, `llmenv doctor` says that indexing is unconfined.
They name each configured root that the server does not cover, with the command to record it.
They also name a recorded root that no configured root covers.
A `PreToolUse` guard denies an `index_repository` call whose `repo_path` is outside the recorded roots,
once any root is recorded.
(changed in v3.13.0) The guard reads the roots of the `codebase_memory` entry whose `when` tags are active, which is the server of the session.
When no entry's tags are active, as after a `cd` out of the project, or when the scopes cannot be read, it reads every entry, as before.
The entries are those of `config.yaml` and of the bundles that fire, as `llmenv export` merges them.
A `bundle.yaml` that cannot be read denies the call, because its entry may set the roots.
The deny text asks you to record the folder.
The guard also denies a call while the recorded roots cannot be read, and denies a relative `repo_path`.
codebase-memory-mcp has no command to remove a root.
To return to unconfined indexing, delete `<cache dir>/allowed_roots`.
To keep some roots, edit that file.

The background watcher is a setting of codebase-memory-mcp itself, not of llmenv.
Turn it off with `codebase-memory-mcp config set watcher_enabled false`.

Multiple `codebase_memory` entries may be active simultaneously — each is an
independent local process, not a shared resource like the memory backend, so
there's no "at most one active" restriction.

On `SessionStart`, llmenv fires a fire-and-forget `codebase-memory-mcp cli index_repository` call for the active project.
A repository indexed from the CLI is not watched by the server, and `index_status` reports that.
Freshness comes from the MCP session rooted in the project, which runs the server's background auto-watch (`auto_watch`, upstream default `true`) and re-indexes on git changes.
llmenv doesn't implement its own reindex scheduling on top of that. (changed in v3.13.0)

(changed in v3.11.2) llmenv's model guidance covers codebase-memory-mcp 0.12.0 tools, which are the same 17 tools as 0.11.0.
They include `get_file_outline` and `compare_graphs` for detailed code inspection and change detection. (changed in v3.13.0)

The index format changed from 1 to 2 in codebase-memory-mcp 0.12.0.
After an upgrade from 0.11.0 or earlier, the first session in each project rebuilds that project's index once.
llmenv starts that index at session start, so large repositories are slow once.
The rebuild drops `CROSS_*` edges until `index_repository(mode="cross-repo-intelligence")` runs again. (changed in v3.13.0)

### The `index_repository` name guard

(added in v3.11.0)

`index_repository` takes an optional `name` that overrides the project key
its index is stored under. codebase-memory-mcp doesn't check whether that key
already belongs to a different repository, and a full reindex deletes and
recreates the index file — so one call can replace an unrelated project's
index with the current repo's data
([upstream #1578](https://github.com/DeusData/codebase-memory-mcp/issues/1578)).
A scoping root — if configured — wouldn't prevent this either way: it bounds
the tree that gets *read*, not the key that gets *written*, and
codebase-memory-mcp's own default cache directory is one directory shared by
every project you've indexed.

When codebase-memory-mcp is active, llmenv registers a `PreToolUse` hook that
**denies any `index_repository` call carrying a `name`**, explaining why in
the deny reason. Calls without `name` — including llmenv's own
`SessionStart` auto-index — are unaffected, so the tool stays auto-allowed
and no per-session prompt appears.

This covers Claude Code and opencode, both of which receive the MCP server.
Claude Code matches the hook to that one tool; opencode's plugin API has no
per-tool matcher, so the hook runs on every tool call there and filters by
name itself — which is why it is registered only when the MCP is wired.

If you genuinely need a custom project key, run `codebase-memory-mcp` yourself
so overwriting an existing index is a deliberate choice:

```bash
codebase-memory-mcp cli index_repository '{"repo_path": "/path/to/repo", "name": "custom-key"}'
```

(changed in v3.11.2) The same hook also denies `index_repository` with
`persistence: true`. That option makes codebase-memory-mcp write
`.codebase-memory/graph.db.zst` into the indexed repository, and because the
tool is auto-allowed, a model could otherwise add that artifact to a repo
without a prompt. To share a graph artifact on purpose, run
`codebase-memory-mcp` from a shell.

`codebase_memory` and `memory` (ICM) are fully independent: both can be
active at once, and llmenv does not coordinate between them.

See [Configuration → `features.codebase_memory:`](configuration.md#featurescodebase_memory)
for the full field reference.

## Security considerations

The memory backend has no transport security and no access control:

- The proxy binds to `<listen_host>:<port>`. With `listen_host: 0.0.0.0` that is
  every interface, and llmenv warns when it starts such a proxy. Every client
  connects over plaintext **`http://`** — there is no TLS, so anything stored
  in memory crosses the wire in the clear.
- There is no authentication. Any host that can reach `<addr>:<port>` can read
  and write the memory backend. Access is gated **only** by network reachability
  — that is the trust model.

llmenv checks the address of an MCP endpoint against its private-network and SSRF rules before it connects, and the client follows no redirect (changed in v3.12.0).
Before v3.12.0 a client with no configured headers followed up to 10 redirects, and a redirect could reach an address that the check had not approved.
A tool call that the server answers with `isError: true` fails in llmenv, so a failed store is not recorded as stored (changed in v3.12.0).

The client refuses a plain `http://` URL when any address that it resolves to is public (added in v3.12.0).
Plain `http://` stays allowed for loopback, private (RFC 1918), link-local (`169.254.0.0/16` and `fe80::/10`), unique-local (ULA), and CGNAT (100.64.0.0/10, used by Tailscale) addresses.
(changed in v3.16.0) Link-local addresses were public before, so `llmenv doctor` warned about a `.local` host that resolved to `fe80::`.
For a remote `icm serve` on a public address, put it behind `https://`.

llmenv applies the same rule when it renders the MCP config for the agent (added in v3.12.0).
A `host:` `addr` for the memory server, or an `mcp:` entry with an `http://` URL, that is a public IP literal fails `llmenv export`, `llmenv regenerate`, and `llmenv doctor`.
The error names the server and says to use `https://`.
Before v3.12.0, only llmenv's own client refused cleartext to a public address, and the agent still connected in clear text with its bearer headers.
`llmenv doctor` also warns when the hostname of an `http://` URL resolves to a public address.
llmenv does not look up hostnames at render time, so only `doctor` can find this case.

Deploy it only on a network you trust (home LAN, a private VPN, a firewalled
subnet). Do not expose the port to the public internet, and do not point the
`host:` `addr` at a publicly routable address. If you need to bridge hosts
across an untrusted network, tunnel the port over SSH or a VPN rather than
opening it directly.

## Diagnostics

List the MCP servers that resolve for the current environment:

```bash
llmenv status mcps
```

`llmenv doctor` flags orphaned MCP config:

- a server (or the memory backend) whose tags are never emitted by any scope
  (it can never activate),
- a memory `server_host` with no entry in the `host:` table.

(added in v3.12.0) On the host that serves memory, `llmenv doctor` also reports the ICM server version.
It warns below 0.10.60, where adaptive recall returns little, and below 0.10.64, where the ranking is weaker.
(changed in v3.13.0) It also warns below 0.11.3, where recall cannot answer in JSON, so the tool-failure recall matches the memory summary only.
(changed in v3.14.0) It also warns below 0.11.5, where JSON recall has no record ids, takes one query per call, and has no `icm_memory_related`. The fix line reads `Fix: upgrade icm to 0.11.5 or later`.
When this host serves memory and `icm` is not on `PATH`, the warning names the fix: install icm 0.11.5 or later.

```bash
llmenv doctor
```

### Session-start health check (added in v3.12.0)

llmenv manages two MCP servers: the memory server (ICM) and `codebase-memory-mcp`.
A server that is stopped, or that holds its socket but never answers, used to leave the session
without memory or a code graph, with no sign of it.

At session start, llmenv now sends a real MCP `initialize` request to each of these servers.
It sends the requests in parallel and waits up to 5 seconds for each answer.
A remote server such as ICM gets an HTTP request.
A local server such as `codebase-memory-mcp` is started for the check and is stopped afterward.

If a server does not answer, the session start output names the server, the reason, what stops working,
and the command that fixes it.
A server that answers adds nothing to the output.

When this host serves memory and the proxy is stopped, llmenv starts the proxy first, as `llmenv export` does.
Then it asks again before it reports anything.
llmenv does not restart a proxy that holds its port but does not answer.
The notice tells you how to stop that proxy instead.

`llmenv doctor` runs the same check.
Its `MCP servers:` section prints one line for each managed server: a pass, or a warning with the reason and the fix.

### Background work: request ids and checkpoints (added in v3.12.0)

Three jobs run in a detached child so a hook returns at once:
post-session consolidation, the ICM store of a web fetch, and the `codebase-memory-mcp` index.
(changed in v3.16.0) Transcript events go to the [transcript queue](#transcript-queue) and have no job file.
Each job writes a checkpoint file under `<state dir>/checkpoints/` before it starts,
and deletes the file when it succeeds.
If the child dies, or ICM is down, the file stays.
The next session start runs the job again, up to 3 attempts and at most 20 jobs for each start, and `llmenv doctor` lists what is left.
llmenv deletes a checkpoint after 7 days.
(changed in v3.13.0) A job runs in the working directory of its first run.
When that directory is gone, the session start deletes the checkpoint and shows one notice that names the job.
A failed start of a resumed job uses up one of its 3 attempts.
Consolidation keeps the model summary in its checkpoint, so a resume never pays for the model twice.
The index job is not resumed, because every session start runs the indexer anyway.
(added in v3.15.0) A second index job of one project stops at once while the first runs, because each job holds a lock file beside its checkpoint, and the lock ends with the job.
See [Background work](troubleshooting.md#background-work-that-did-not-finish).

(added in v3.14.0) If llmenv cannot save a checkpoint, it shows a notice at every session start until the state folder is fixed.
The save is what fails, so llmenv cannot store a count of failed starts toward the 3-attempt cap.

A resumed memory store must not store the same thing twice.
llmenv derives a request id from the event, so a resume sends the same id.
The child records each stored id in `<state dir>/idempotency/<session>.json` (the last 1000 ids)
and skips an id that is already there.
The id also goes to ICM as the keyword `request:<id>` on a memory,
and in the `metadata` of a transcript record.
ICM accepts no request id yet, so a write whose response was lost can still land twice.

## Troubleshooting

### Wrong role on a host

Which host runs the memory server keys off whether the current host matches a
host-scope whose id equals `server_host`. Verify the active scopes and tags:

```bash
llmenv status scopes
llmenv status tags
```

### Client can't reach the server

Confirm the `host:` entry resolves and the port is open on the server host:

```bash
nc -vz fixed.local 7878
```

### Server not activating

The server only renders when one of its tags is active. Check that a scope in
the current environment emits a matching tag (`llmenv status tags`).

### Proxy won't start

(added in v3.8.0)

The warning from `llmenv export` quotes the tail of the proxy's log. For the full
output, read it directly:

```bash
tail -50 "${XDG_STATE_HOME:-$HOME/.local/state}/llmenv/mcp-proxy.log"
```

A common cause is a dependency resolution `mcp-proxy` can't import — it declares
an open-ended `mcp` requirement, so `uvx mcp-proxy` can pick a combination that
fails at import time. Pinning the install sidesteps it:

```bash
uv tool install mcp-proxy --with "mcp<2"
```

To reproduce a cold start deliberately, restart the proxy through llmenv
(added in v3.12.0):

```bash
llmenv doctor --restart-memory-proxy
```

## Tag-scoped memory and the env var contract

llmenv bridges the active scope into memory so that context can be stored once
and recalled in *any* environment sharing the same tags — even across different
projects. Two mechanisms carry this:

### `LLMENV_ICM_CONTEXT`

On every `llmenv export`, llmenv emits `LLMENV_ICM_CONTEXT`: a markdown chunk
encoding the active tags, the firing bundles, and (when a project marker is
active) the project name and description. Its shape:

```text
## llmenv context
Active tags: `office`, `rust`
Bundles: `base`, `office-tools`

Store scope-specific memory under keyword `llmenv-tag:<tag>` (per tag)
or `llmenv-bundle:<bundle>` (per bundle) so it is retrievable across
projects. On each turn, llmenv auto-recalls memory under these tags'
`llmenv-tag:<tag>` and bundles' `llmenv-bundle:<bundle>` keywords
across all projects.

**Project:** MyApp — Customer-facing API
```

Agents read this to learn which tags are live and how to key memory so it
follows the tag rather than the project.

### Keyword convention

- `llmenv-tag:<tag>` — memory keyed to a tag. Stored once, retrieved in any
  environment where that tag is active. The TurnStart hook recalls this keyword
  automatically across all projects (see [Lifecycle hooks](#lifecycle-hooks)).
- `llmenv-bundle:<bundle>` — memory keyed to a bundle, retrieved whenever that
  bundle fires. The TurnStart hook recalls this keyword automatically across all
  projects (parallel to `llmenv-tag:<tag>`).

### Lifecycle hooks

llmenv provides engine-neutral lifecycle hooks (`hook-run` command) for three
neutral events:

- **SessionStart** — `hook-run session_start` injects the session wake-up pack
  (`icm_wake_up`) containing your critical memories (by importance and recency).
  (changed in v3.12.0) Claude Code shows it under
  `[ICM MEMORY CONTEXT (session start)]`; a resumed or forked session skips the
  call, because its conversation already holds the earlier pack.
  (changed in v3.13.0) The pack also holds the session project's own memories,
  from a project-scoped recall. A memory that icm cut short is dropped whole.
- **TurnStart** — `hook-run turn_start` injects recalled context at the start of
  each agent turn (`icm_memory_recall`). It issues one **project-unfiltered**
  recall per active tag keyed on `llmenv-tag:<tag>`, and one per active bundle
  keyed on `llmenv-bundle:<bundle>` — so memory stored under a tag or bundle in
  one project surfaces when the same tag or bundle activates in another. It
  finishes with a natural-language recall on the active tags, filtered to the
  session's project (changed in v3.12.0: before, ICM filtered it by the
  working directory of the `icm serve` process, which names an unrelated
  project when ICM runs on another host). With `adaptive_recall` on, the
  adaptive flow replaces this recall. (changed in v3.11.2) Recalls run from
  most to least specific scope: tags from the
  project's `.llmenv.yaml` and `$LLMENV_EXTRA_TAGS`, then bundles, then tags
  from content, network, user and host scopes, then tags no scope supplied (such
  as the OS tag), then the natural-language recall. The injected text is capped
  at 8,000 bytes of whole memory records, duplicates are dropped, and one line
  reports how many lower-priority memories were left out. Claude Code saves a
  hook output above about 10 KB to a file and shows the model only a 2 KB
  preview, so without the cap the most specific memories could be cut off.
- **SessionEnd** — `hook-run session_end` stores the active scope context
  (`icm_memory_store`) when the session closes, under the topic `llmenv-scope-context`.
  A recall across all projects leaves these records out, because each one describes the project that stored it
  (changed in v3.13.0).

The Claude Code adapter registers `SessionStart`, `SessionEnd`, and (added in v3.12.0)
`PostModelSwitch` unconditionally —
`hook-run` itself no-ops cheaply when no memory backend is configured, so this
costs nothing for users who only want [session logging](configuration.md#session_log)
and not ICM memory.
It registers `TurnStart` (a `UserPromptSubmit` hook) only when the ICM memory server is
one of the resolved MCP servers, because that hook runs on every prompt.
Only the Claude Code adapter registers these `hook-run` hooks by itself.
`PostModelSwitch` exists in Claude Code only.

Each hook talks to the memory backend over MCP. Failures degrade gracefully: a
missing or unreachable backend logs a warning and exits cleanly (exit code 0) so
hooks never block the agent. See [`docs/commands.md`](commands.md#hook-run) for
details.

### Adaptive recall (added in v3.12.0)

By default, llmenv sends each memory once per model context.
It chooses memories from the prompt, the recent tool calls, the newest tool error, and the task of a new subagent.
A compaction or `/clear` resets the state, so the scope-tagged memories go out again.
(changed in v3.16.0) The query of a prompt or a subagent has 200 characters at most, because the time of a recall follows the length of its query.
An error recall keeps 600 characters.
Set `features.memory[].adaptive_recall: false` to send the same scope-tagged memories on every prompt.
See [`memory:`](configuration.md#featuresmemory) and [`hook-run`](commands.md#hook-run).

(changed in v3.13.0) A prompt recalls the session project and the global topics first.
The keyword and topic fanouts run only when those recalls leave room in the 8,000-byte budget, because fanout memories only fill the bytes that are left.
A recall skipped for the budget counts in the "recall queries skipped" notice.
When the budget is already full before the first recall, no recall runs for that prompt.
When the first recalls take more than half of the turn budget, 1.5 seconds by default, the fanouts do not run, and the llmenv log records the skip.

(added in v3.15.0) The recall calls of one hook run share a time budget.
By default, a session start has 5 seconds, and a prompt and a subagent start have 3 seconds each.
A call that runs past the budget is cut, and the agent gets a notice that names the budget.
A slow memory server therefore cannot hold a prompt or a subagent start for longer than the budget.
A cut call is not a failed recall, and a scope set with a cut call is not marked as sent.
The recall circuit breaker counts a call that started in time and was cut as a failed call.
A call that the budget cut before it started is not counted.
After three failed recall calls in a row, the breaker skips recall for five minutes.
(changed in v3.16.0) Each agent hears about an outage one time in a session, and one time when recall works again.
(changed in v3.16.0) Set `session_start_budget_secs` and `turn_start_budget_secs` on the
`features.memory` entry to change the two budgets, from 1 to 20 seconds.
With a key set, each recall call of that flow can take half of the budget, and 2 seconds at least.
The keys do not change the recall of a failed tool call, which keeps a timeout of 2 seconds.
They have no effect with `adaptive_recall: false`.

### Saved session start

(added in v3.16.0)

The saved copy needs `adaptive_recall`, which is on by default.
llmenv keeps a copy of the last good session-start memories in the state directory, readable by your user only.
When the memory server gives no answer at session start, llmenv sends the saved copy and tells the agent how old it is.
Each part has its own copy: the wake-up pack, the project memories, and each scope recall.
Set `recall_cache_max_age_hours` on the `features.memory` entry to change the age limit of 24 hours.
The value `0` turns the copy off and deletes the copy of the current project.

When the circuit breaker skips the scope recalls of a prompt, a later prompt runs them.

### Transcript queue

(added in v3.16.0)

Each hook appends its event to a file in `<state dir>/transcript-queue/`, one file for each session and memory server.
The hook does not call the memory server, so a slow or dead server cannot delay or fail it.
One background sender records the events in order, and starts the transcript of a session when it sends the first one.
Tool events that follow each other become one record with the role `tool`, 16 KB at most.
Such a group is ready when the next event does not fit, when a prompt or a reply follows, or after 60 seconds.
A ready group goes out the next time the sender runs.
An event of any session, or `llmenv drain`, starts the sender.
The text names the time, tool, and kind of each event.
(changed in v3.16.0) A record of a tool result holds no image data and no content that the model never saw.
The result of an edit tool does not repeat the input of the call or the old file.
A record over the size limit keeps valid JSON: llmenv cuts its long strings.
When the server does not answer, the events wait on disk for up to 7 days.
The queue holds 1 GB at most. When it is full, llmenv drops new tool events and keeps all other events.
The agent gets one notice at the start of an outage, one each hour while events wait, and one when the queue is empty again.
`llmenv doctor` shows the number of waiting events, the age of the oldest one, and the server that they wait for.
A record that the server refuses 3 times, at least 1 hour apart, is skipped with a notice.
A crash or a timeout can store one record two times. Both copies have the same `request_id`.

When an `icm_memory_store` call of the agent does not reach the server, llmenv saves it (added in v3.16.0).
A session start stores it, and with the transcript on, the sender does also after it reaches the server.
The sender starts a failed job again one time each hour at most.
This needs `adaptive_recall`, which registers the hook for a failed tool call.
A call that ICM refused is not saved.
A call that timed out or lost its connection can be in ICM already, so ICM can get one memory two times.

### Write breaker

(changed in v3.16.0) The transcript queue has one breaker for each server, in `write-breaker-<key>.json`.
There, every failure counts, also an HTTP error such as 401, but not a record that the server refuses.
The rest of this section covers the other memory writes.

(added in v3.15.0) Memory writes have their own circuit breaker, which keeps a slow server from costing one timeout for each queued write.
The writes are the transcript records, the stores of web memories, and the rules that a consolidation run stores.
After three slow calls in a row, the breaker skips writes for five minutes and prints one notice.
A slow call is a timeout or a refused connection.
An error that the server sent back does not count.
A skipped write keeps its job file in the state folder, and the transcript drain runs it later.
The write breaker keeps its state in `write-breaker.json`, apart from the recall breaker.
A queued record or store that fails because the server is slow keeps its attempts.
So a long outage does not drop it after three tries.
A job that is older than seven days is dropped, with a notice.
A session start starts the one transcript drain, and it does not start a process for each queued record.

(added in v3.16.0) The command [`llmenv drain`](commands.md#drain) records the whole queue on demand and prints the progress.

(added in v3.15.0) The hook processes of one memory server share one MCP session.
The first process negotiates the session and saves its id in the state folder, in a file named `mcp-session-<hash>.json` that only the owner can read.
Each later process reads the id for up to 10 minutes, so it skips the `initialize` round trip.
A session that the server rejects is dropped from the file, and the call retries once with a new session.
Before, each hook process and each detached record job opened its own session. A transcript audit of one busy server found a new transport for 92% of the tool calls.

(changed in v3.13.0) After a tool error, a memory is injected only when its summary or keywords share a distinctive word or an error code with the error.
A distinctive word has four or more characters and is not a common error word such as "error" or "failed".
ICM ranks the best of an unrelated set near the top score, so the score alone cannot tell a related memory from an unrelated one.

(changed in v3.14.0) The hook reads each recall in the JSON form of icm 0.11.5 or later, and it remembers a sent memory by its ICM record id.
Two memories with the same text and different ids are both sent.
A session state from an older llmenv holds the hash of each sent text; the hook still skips those memories, and records their ids from then on.
A recall reply that is not a JSON list of records counts as a failed recall call.

(added in v3.13.0) `llmenv doctor` reports the failure rate of the last 200 recall calls in a `Memory recall:` section.
See [`doctor`](commands.md#doctor).

### Fetched pages (added in v3.2.0)

After a `WebFetch` or `WebSearch` call, a detached child stores the first 1,000 characters of the result in ICM at importance `low`.
(changed in v3.13.0) The topic is `web-fetch-<project>`, with the project of the session, so only that project's own recall returns the page.
A recall across all projects leaves out every `web-fetch` topic.
A page from a session with no known project is stored under `web-fetch`.
To remove the pages of one project, run `icm_memory_forget_topic` with its `web-fetch-<project>` topic.

### Post-session consolidation (added in v3.12.0)

Consolidation runs from the `session_end` hook.
It reads only the memories of the current project and stores each new rule under `llmenv-consolidation-<project>`.
(changed in v3.14.0) It reads the JSON form of the ICM recall, so it needs icm 0.11.5 or later.
When the reply is not a JSON list of records, the run stops, logs the reason with the fix, and tries again at the next session end.
See [Post-session consolidation](configuration.md#post-session-consolidation).

### ICM growth

(added in v3.16.0)

ICM has no setting that removes old data, and it gets slower as its data grows.
`llmenv doctor` has a `Memory growth:` section that warns before the data becomes a problem:

| Check | Warns when | What to do |
| --- | --- | --- |
| Transcript size | ICM holds more than 400,000 transcript messages, or it does not answer in 10 seconds. Its writes time out near 500,000. Doctor checks this only while `session_log.transcript` is on. | Delete old transcripts, such as with `icm transcript prune` on the server host. |
| Transcript age | The oldest message is older than 97 days. Doctor checks this only for a memory server that other hosts use, and only while `session_log.transcript` is on. | Check the cleanup job on the server. |
| Large topics | A topic holds more than 100 memories. | Run [`llmenv memory consolidate <topic>`](commands.md#memory). |

Three kinds of data grow, and each one has its own cleanup:

- **Memories.** Use [`llmenv memory prune`](commands.md#memory) for old memories of low importance, and `llmenv memory consolidate` for a large topic.
- **ICM transcripts.** ICM has no call that deletes them over MCP, so llmenv cannot do it.
  On the server host, `icm transcript forget <session>` deletes one session.
  Make a backup of the database before you delete.
  With icm 0.11.12 or later, `icm transcript prune --older-than <DAYS>` deletes old messages and empty sessions there, and `--dry-run` only counts them.
  It also rebuilds the search index and runs `VACUUM`, which needs free disk space of up to two times the size of the database.
  For a daily cleanup, run a job on that host that deletes old rows of the `messages` table in small transactions.
  Tool messages are about 90% of the rows, so a shorter age for them saves the most.
- **Session files of Claude Code.** Claude Code deletes them itself, after the number of days in its `cleanupPeriodDays` setting.
  The default is 30. A lower number saves disk space, and a higher number keeps old sessions available for `claude --resume`.
  Set it in the native Claude Code settings:

  ```yaml
  native:
    claude_code:
      cleanupPeriodDays: 30
  ```

### Session logging

`hook-run session_start`/`hook-run session_end` also drive
[`session_log:`](configuration.md#session_log) — llmenv's separate
event-stream feature that records lifecycle/scope (and, with `verbose: true`,
every prompt and tool call) to a local file and/or ICM's transcript store. It
shares the same MCP-only-access rule as the memory backend above, but is
otherwise independent: it has its own on/off switch, doesn't require
`features.memory:` to be configured, and a down ICM never blocks its file
sink. See the [`session_log:` reference](configuration.md#session_log) for the
full field list and `icm_transcript_search` query recipes.

### SessionStart injection

The Claude Code adapter registers a `SessionStart` hook. Alongside
`check-stale` (drift detection), llmenv records the active tag/bundle set to a
`0600` state file (`icm.json` in the state dir) so the hook can surface the
keyword convention to the agent at startup. The `hook-run session_start` command
is also invoked at session start to inject ICM memory.

### Related introspection vars

`LLMENV_ICM_CONTEXT` is one of several vars `export` emits. The full set —
`LLMENV_ACTIVE_SCOPES`, `LLMENV_ACTIVE_TAGS`, `LLMENV_ACTIVE_BUNDLES`,
`LLMENV_ACTIVE_PROJECT`, `LLMENV_PROJECT_ROOT`, `LLMENV_ICM_CONTEXT` — is
documented in the [README](https://github.com/phaedrus1992/llmenv/blob/main/README.md#introspection-environment-variables)
and [Concepts](concepts.md#introspection).
