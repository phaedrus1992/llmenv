# Plugin version pins and version warnings

Status: approved by the owner on 2026-12-22.
Base branch: `release/3.x`. Milestone: `v3.16.0`.
Issue: #4483. Split out: #4612 (a skill states which plugin version it needs).

## Intent

A plugin marketplace such as `applied-ai` follows its `main` branch.
On `plugin-sync`, nbl-dev moved to 6.0.0, which removed two skills that other skills call.
Nothing said that a major version changed.
The owner wants to hold one plugin at a version while the rest of its marketplace moves, and wants a loud warning when a sync crosses a major version.

## Goals

1. A `plugin-collection` entry can pin one plugin to a major version, an exact version, or a commit.
2. A sync warns when a plugin crosses a major version, with or without a pin.
3. `llmenv status plugins` shows the version of each plugin.

## Non-goals

- A skill that states the plugin version it needs. That is #4612.
- A pin for a plugin of a reserved marketplace, such as `claude-plugins-official`. Claude Code accepts these from GitHub only, so llmenv cannot put its own folder in place.
- A pin for a plugin that its marketplace takes from another repository. That marketplace entry has its own `ref` and `sha`.
- A tag form other than `<plugin>--v<version>`. A commit pin covers those marketplaces.
- A version range, such as `>=5 <7`.
- A pin in the `plugins` list of a bundle. llmenv ignores that list today, which is #4615.
- The wrong folder that opencode and Crush use for a plugin with no pin. That is #4616.

## Anti-goals

- A pinned plugin that silently loads the unpinned copy. llmenv drops the plugin with a notice instead.
- A network call during `export` or a hook.

## Approaches

| Approach | Tradeoff | Decision |
|---|---|---|
| A. llmenv fetches the pinned copy and puts it in the marketplace folder that the engine reads | The plugin keeps its ID. llmenv has to assemble a folder. | The owner picked this. |
| B. A second, inline marketplace with a `git-subdir` source | Documented by Claude Code and by applied-ai. The plugin gets a new ID, such as `nbl-dev@applied-ai-pinned`, so a setting that names the old ID stops matching. | Fallback only. |

### What we tested

The tests ran on 2026-12-22 with Claude Code 2.1.355, in throwaway config folders.

- An `installPath` in `installed_plugins.json` does not pin a plugin of a `directory` marketplace. Claude Code read the marketplace folder (`readFromFolder`) and loaded the newer copy. The assembled folder is therefore necessary.
- An assembled folder loads the pinned copy under the same ID, also when the plugin folder is a symbolic link.
- An unpinned plugin in the same assembled folder loads through a link to the live clone.

## Config

```yaml
plugin-collection:
  - name: netbox
    when: [user-ranger]
    plugins:
      - "applied-ai:nbl-dev@5"        # newest 5.x.y release
      - "applied-ai:nbl-qa@1.4.0"     # exactly 1.4.0
      - "dev-commons:nbl-diag@0123456789abcdef0123456789abcdef01234567"   # one commit
      - "applied-ai:ai-native-repo"   # no pin, as today
```

Parse in two steps. The regex reads the shape, and the code checks the meaning.

| Shape of the text after `@` | Meaning |
|---|---|
| `[0-9]{1,5}` | Newest release with that major version. A pre-release never matches. |
| parses as a full semver version (`semver` crate) | That exact version. A pre-release is allowed here. |
| 40 or 64 lowercase hex digits | That commit. |

Any other text is a config error that names the entry and the three forms.
`6.1` is an error too, because it can mean two things.

Replace `split_plugin_ref` with a `PluginRef` type (marketplace, plugin, optional pin) and one parser that returns an error with a reason.
Its callers are in `validate.rs`, `resolve.rs`, `status.rs`, `doctor.rs`, and `doctor/marketplace_names.rs`.

Config errors at validation time:

- A pin on a plugin of a reserved marketplace.
- A pin on a plugin of a local path marketplace. The fix names the two options: check out the version there, or remove the pin.

Two active collections can name the same plugin:

- One has a pin and the other has none: the pin wins.
- Both have a pin, and the text differs: resolution fails with an error that names both collections.

A marketplace source with its own `#<ref>` can hold a pinned plugin. The plugin pin wins for that plugin.

## Sync

`llmenv plugin-sync` does this for each selected plugin with a pin:

1. Find the commit. For a version pin, run `git ls-remote --tags` on the marketplace source and read the tags `<plugin>--v<version>`. For an annotated tag, use the peeled commit (`^{}`). For a major pin, take the highest version. For a commit pin, there is nothing to look up.
2. When the folder of that commit is not in the cache, fetch the commit with the present `git_clone_commit` into a staging folder, then rename it into place.
3. In that clone, read `.claude-plugin/marketplace.json` and find the plugin. Its source must be a relative path, which gives the plugin folder at that commit. Check the path with the present `clean_subdir`. A source of `./` is the root of the clone, which `clean_subdir` rejects today, so handle it before that check.
4. Read `version` from the `plugin.json` there. For a version pin, warn when it differs from the tag.
5. Write the pin record.

Run the remote lookup one time for each marketplace, not for each plugin.

Folders, all below the cache root:

| Path | Content |
|---|---|
| `plugin-pins/<marketplace>/<commit>/` | The clone at one commit. Two plugins at the same commit share it. |
| `plugin-pins/<marketplace>/<plugin>@<pin>.json` | The pin record: commit, tag, version, plugin folder, time of the lookup. |
| `marketplaces-assembled/<hash>/<marketplace>/` | The assembled folder. |

Errors:

- No tag matches: the sync of that plugin fails, names the newest 5 versions that exist, and leaves the old pin record in place. The other plugins still sync, and the command exits non-zero.
- The marketplace cannot be fetched: the whole command fails, as it does today. The pin records and the stored versions do not change, so the next session still uses the old pinned copy.
- The tag lookup fails after the marketplace was fetched: the old record of that plugin stays, the other plugins still sync, and the command exits non-zero.

`check_selected_plugins` and `sync_plugin_payloads` drop a plugin that the live manifest does not list. For a pinned plugin, both use the pin record in place of the live manifest.

## Render

The export path makes no network call. It reads the pin record for the exact pin text in the config.

- Record and clone present: use them.
- Either one missing: drop the plugin with `note_unloaded_plugin`. The cause is "its pinned version is not synced", and the fix is `llmenv plugin-sync`.

When a marketplace has at least one usable pinned plugin, llmenv builds its assembled folder:

1. The hash covers the HEAD commit of the live clone, and the sorted list of plugin name and pinned commit. A different set gives a different folder, so two projects with different pins do not collide.
2. Link each top-level entry of the live clone, except `.git` and `.claude-plugin`, into the folder.
3. Add `.llmenv-pins/<plugin>` as a link to the pinned plugin folder.
4. Write `.claude-plugin/marketplace.json` as a copy of the live manifest. The entry of each pinned plugin is the entry from the pinned manifest, with its `source` set to `./.llmenv-pins/<plugin>`. When the live manifest does not have the plugin anymore, the entry is added.
5. Link the other files of the live `.claude-plugin` folder.
6. Build in a staging folder and rename it into place. When the target is there already, use it.

A live manifest with `metadata.pluginRoot` changes how a relative path resolves. llmenv does not support a pin for such a marketplace, and the sync says so.

`install_location` of the marketplace becomes the assembled folder.
`install_path` and `git_commit_sha` of the pinned plugin point to the pinned folder and commit, so the opencode and Crush adapters read the pinned copy with no change of their own.

`managed_trees` in `settings_managed.rs` gives Claude Code read access to each `install_location` and `install_path`. The assembled folder holds links into the live clone, so the live clone MUST keep its rule. Add a field for the live clone to `ResolvedMarketplace`, and give `managed_trees` both paths.

### Cleanup

The cache cleanup in `src/materialize/cache/gc.rs` treats each top-level cache folder as one unit. It MUST skip `plugin-pins/` and `marketplaces-assembled/`, which get their own rule:

1. A render sets the change time of each pin record and assembled folder that it uses, at most one time per day.
2. `llmenv clean` removes a pin record or an assembled folder that no render used for 30 days, or for `cache_retention_hours` when that is longer.
3. It then removes each pinned clone that no pin record names.

A project that is opened after a longer break gets the "not synced" notice, and one `plugin-sync` restores the pin.

## Version warnings

After each sync, compare the version of each selected plugin with the version of the last sync.
The last versions are in `plugin-versions.json` in the state directory, keyed by the text of the config entry, such as `applied-ai:nbl-dev@5`.
Two projects with different pins therefore do not warn each other, and a changed pin gives no warning.

- A warning goes out when the major number changes, up or down.
- For a 0.x version, a change of the minor number counts, because semver puts breaking changes there.
- A plugin with no pin that is not in the marketplace anymore keeps the error of today.
- A plugin that did not sync keeps its stored version.
- A missing or invalid version is stored as none and gives no warning.
- The first sync of a plugin stores the version and gives no warning.

The warning prints after all sync lines, so it is the last thing on the screen:

```text
WARNING: 1 plugin crossed a major version in this sync.
  nbl-dev@applied-ai  5.9.2 -> 6.0.0
  Skills or commands can be gone or renamed. To stay on the old version, set "applied-ai:nbl-dev@5" and run `llmenv plugin-sync`.
```

The line with the pin goes out only when a tag for the old major version exists. Otherwise the text names the old commit as the pin.
The same text goes to the agent as one notice in the next session.
The warning does not change the exit code.

`llmenv status plugins` adds the version and the pin to each row, for example `nbl-dev@applied-ai 5.9.2 (pinned: 5)`.
A plugin with no version shows its short commit.

## Tests

The pin sync has its own two-call git trait, `PinGit`, with a fake in the tests, so the `GitBackend` fakes stay as they are.
llmenv refuses the `file://` transport, so no test runs real git against a pinned marketplace.

- Parser: each form, `6.1`, an empty pin, a leading `v`, two `@` signs, uppercase hex, a 6-digit major. Add a property test: parse and print give the same text.
- Major pin: the highest of `5.9.2`, `5.10.0`, and `6.0.0-rc.1` for `@5` is `5.10.0`. A tag of another plugin with a similar name (`nbl-dev-extra--v5.0.0`) does not match.
- An annotated tag gives the peeled commit.
- The plugin folder moved between the pinned commit and HEAD.
- The plugin is gone from the live manifest, and the pin still works.
- Two projects with different pins get two assembled folders.
- A missing pin record drops the plugin, and the unpinned copy never loads.
- An unreachable remote keeps the old record.
- Each case in "Version warnings".
- The Claude Code output for one pinned and one unpinned plugin of the same marketplace, with read rules for the live clone, the assembled folder, and the pinned folder.
- The opencode and Crush output for one pinned plugin.
- A plugin with the source `./`.
- The general cache cleanup leaves both new folders alone. The new rule removes an unused record, then its clone.
- Two entries of one plugin with different pins give no warning on alternating syncs.

Manual check before the merge: pin `applied-ai:nbl-dev` to an older version and start Claude Code. Confirm the version in `claude plugin list --json`, and confirm that a skill of a plugin with no pin reads its reference files without a permission prompt.

## Documentation

- `website/docs/plugins.md`: a "Pin a plugin version" section with "(added in v3.16.0)", the sync warnings, and the limits from "Non-goals".
- `website/docs/configuration.md`: the `@` form in the `plugin-collection` section.
- `CHANGELOG-3.md`: one entry for pins and one for the warnings. Then run `scripts/sync-changelog-doc.sh`.

## Order of work

1. Version reading, `plugin-versions.json`, the warning, and the status column. This part needs no pin and gives the first value.
2. `PluginRef`, the parser, and the validation.
3. The tag lookup, the pinned clones, and the pin records.
4. The assembled folder and the render path.
5. The cleanup.

The warning in step 1 names the pin only after step 4 is done. Before that, it leaves out the last sentence.

## Left to the builder

- The names of private functions and types, and the split into modules. `src/plugins/cache.rs` is over its size limit, so the new code goes into new modules.
- The file format version field and the atomic write, with the present helpers.

## Calls that the writer made

The owner can change each of these:

- `@5` follows the newest 5.x release on each sync. It does not freeze.
- `@6.1` is an error.
- A minor change of a 0.x plugin counts as a major change.
- A missing pinned copy drops the plugin and does not fall back to the live copy.
- An unused pin goes away after 30 days.
