<!-- markdownlint-disable MD013 -->

# Plugins & Marketplaces

llmenv can wire agent plugins into the materialized config. Plugins are sourced
from **marketplaces** and grouped into **plugin collections** that are selected
onto scopes by tag — the same model as bundles and MCP servers.

## Marketplaces

(added in v1.0.0)

A marketplace is a named source of plugins, declared at the top level:

```yaml
marketplace:
  - name: superpowers
    source: "https://github.com/obra/superpowers.git"
  - name: local-dev
    source: "~/code/my-plugins"
```

The `source` is classified automatically:

| Source form | Classified as | Behavior |
| ------------- | -------------- | ---------- |
| `https://`, `ssh://`, `git+ssh://` | git | Cloned into the cache |
| `http://`, `git://`, `file:`, `<helper>::<address>`, `ext::...` | git | Rejected when the clone starts (see below) |
| `git@host:owner/repo` (scp-style) | git | Cloned into the cache |
| `/abs`, `~/path`, `./rel`, `../rel`, bare relative | path | Used in place |

`http://` and `git://` are plaintext and unauthenticated.
A `<helper>::` source runs a `git-remote-<helper>` program.
llmenv rejects all of these, and a source that starts with `-`, with an error that names the source.
(changed in v3.12.0) `git://` and the `<helper>::` form are now rejected for plugin sources in a marketplace manifest, as `ext::` and `http://` were before.

A git marketplace `source` can end in `#<ref>` to pin a branch, tag, or commit.
A pinned source is never pulled.
`plugin-sync` re-clones it, so a changed `#<ref>` takes effect on the next sync.
(changed in v3.12.0) The re-clone goes into a staging folder first.
llmenv swaps it into place only after the clone succeeds, and it puts the old clone back if the swap fails.
A failed sync leaves the working clone as it was.

Git marketplaces are cloned once into `<cache_dir>/marketplaces/<name>/`, shared
across every scope, and refreshed by [`plugin-sync`](#syncing). The resolved git
HEAD is mixed into the materialized scope's content hash, so a marketplace update
re-renders the agent config. Local-path marketplaces are content-hashed by their
current state and need no sync.

Claude Code registers a clone under the name in its `marketplace.json`, not under the config key.
`llmenv doctor` warns when the two differ, and the plugins of that marketplace do not load until they match (added in v3.14.0).
Rename the config key to the manifest name.

### Plugin sources in a marketplace manifest

(added in v3.12.0)

A plugin entry in a marketplace's `.claude-plugin/marketplace.json` has a `source`.
llmenv reads these forms:

| `source` | Result |
| --- | --- |
| `"./path"` | A plugin inside the marketplace clone. |
| `"https://host/repo.git"` | A separate clone under `plugin-payloads/`. |
| `{"source": "url", "url": ...}` | The same as a plain URL. |
| `{"source": "github", "repo": "owner/name"}` | A clone of `https://github.com/owner/name.git`. |
| `{"source": "git-subdir", "url": ..., "path": ...}` | A clone of the repo. The plugin is the folder `path`. |
| `{"source": "npm", "package": ..., "version": ...}` | Left to the engine, which installs it from npm. |

`url`, `github`, and `git-subdir` sources accept a `ref` and a `sha`.
A `git-subdir` `url` is a clone URL or `owner/name`.
A `sha` must be a full commit id (40 hex digits, or 64 in a SHA-256 repo).
A `sha` or `ref` that is not a string is an error, not an unpinned clone.
llmenv fetches that one commit, so the plugin does not move when the branch does.
When an object has a `sha` and a `ref`, the `sha` wins.
A `ref` selects a branch or tag, and no pin uses the default branch.
When an object has both `url` and `repo`, `url` wins.
`plugin-sync` re-clones a pinned plugin, so a changed `ref` or `sha` takes effect on the next sync.
An unpinned plugin is pulled.

A malformed entry is skipped with a warning that names the entry, the value, and the fix.
This covers a `repo` that is not `owner/name`, a `sha` that is not a full commit id,
a `ref` that is empty or unsafe, and a `path` that is not a relative folder inside the repo.
The `archive` kind is skipped with a warning that names the kind, because llmenv does not fetch it.
A `command` source, such as the `xcode` plugin of the official marketplace, stays in the list (added in v3.14.0).
Claude Code runs the command, shows you the command to accept, and loads the directory that the command prints.
llmenv runs nothing, so a marketplace cannot make llmenv execute a command.
A `command` source with no `command` string is skipped with a warning.
`llmenv plugin-sync` prints the command of each such plugin, so you see what Claude Code will ask you to accept.
A plain string source that starts with `npm:` or `command:` is skipped with a warning, because llmenv reserves those prefixes for object sources.
An object with neither `url` nor a github `repo` is skipped with a warning.

## Plugin collections

A `plugin-collection` is a named bag of plugins that activates by tag:

```yaml
plugin-collection:
  - name: dev
    when: [me]
    plugins:
      - "superpowers:caveman"      # <marketplace>:<plugin>
      - "superpowers:brainstorm"
```

Each entry is a `<marketplace>:<plugin>` reference, where the left half names a
declared marketplace. The union of all selected collections' plugins is what gets
wired up for the active environment.

You can also list plugins directly under `capabilities.plugins` (global) or in a
bundle's `bundle.yaml` — they merge with collection-selected plugins.

## Pin a plugin version

(added in v3.16.0)

A marketplace follows its default branch. To hold one plugin at a version while the rest of its
marketplace moves, add a pin to its entry:

```yaml
plugin-collection:
  - name: netbox
    when: [me]
    plugins:
      - "applied-ai:nbl-dev@5"      # the newest 5.x.y release
      - "applied-ai:nbl-qa@1.4.0"   # exactly 1.4.0
      - "dev-commons:nbl-diag@0123456789abcdef0123456789abcdef01234567"  # one commit
      - "applied-ai:ai-native-repo" # no pin
```

A version pin needs release tags of the form `<plugin>--v<version>` in the marketplace repository.
A major pin takes the newest release with that major version, and never a pre-release.
A commit pin takes the full commit id, and works without tags.

Run `llmenv plugin-sync` after you add or change a pin.
It fetches the pinned copy. Until then, llmenv does not load the plugin, and says why.
It never loads the unpinned copy in place of a pinned one.

`llmenv clean` removes a pinned copy that no session used for 30 days, or for
`cache_retention_hours` when that is longer. One `plugin-sync` brings it back.

Limits:

- A marketplace of Anthropic, such as `claude-plugins-official`, takes no pin.
- A local path marketplace takes no pin. Check out the version there.
- A plugin that its marketplace takes from another repository takes no pin, because that
  marketplace entry has its own `ref` and `sha`.
- A marketplace that sets `metadata.pluginRoot` takes no pin.
- Two collections that pin one plugin must use the same pin.

## Version warnings

(added in v3.16.0)

`llmenv plugin-sync` records the `version` of each plugin's `plugin.json`.
When a sync changes the major version of a plugin, it prints a warning after all other lines, and
the next agent session gets the same warning one time. For a `0.x` version, a change of the minor
number counts too. The warning does not change the exit code.

For a plugin that takes a pin, the warning also gives the pin that holds the old version: the old
major when a release tag for it exists (the exact version for `0.x`), and else the old commit.

## Where plugins materialize

The Claude Code adapter renders selected plugins into `settings.json`:

- `extraKnownMarketplaces` — each referenced marketplace as a `directory` source
  pointing at its local clone under `<cache_dir>/marketplaces/<name>/`.
- `enabledPlugins` — each selected plugin as `plugin@marketplace`, all enabled.

## Syncing

```bash
llmenv plugin-sync
```

Clones any missing git marketplaces and fast-forwards those already present.
A marketplace or plugin source with a pin (`#<ref>`, `ref`, or `sha`) is re-cloned instead of pulled.
Run it after adding a marketplace or to pull upstream plugin updates. Local-path
marketplaces are skipped (they're read in place).

## Inspecting

```bash
llmenv status plugins         # plugins with their version and pin (added in v3.16.0)
llmenv status marketplaces    # marketplaces, marking those referenced by selected plugins
llmenv status plugins         # plugins, marking those the active scope selects
```

`llmenv doctor` flags plugin orphans: a collection no scope can select, a
marketplace no selectable collection references, and a plugin referencing an
undeclared marketplace.
