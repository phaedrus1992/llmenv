# Releasing llmenv

Releases are **tag-triggered**. Pushing a `v*` tag to GitHub fires
[`.github/workflows/release.yml`](.github/workflows/release.yml), which does all
the publishing work:

- builds the cross-platform binaries (Linux x86_64, Linux arm64, macOS x86_64, macOS arm64)
  with SHA-256 checksums and SLSA provenance,
- publishes the crate to [crates.io](https://crates.io/crates/llmenv)
  (`publish-crate` job),
- creates the GitHub Release with the binaries attached,
- bumps the Homebrew formula in `phaedrus1992/homebrew-tap`.

[`cargo-release`](https://github.com/crate-ci/cargo-release) owns only the local
prep: bumping the version and rolling the changelog into a single commit. It is
configured (in [`release.toml`](release.toml)) to **not** publish, tag, or push
— see [Why cargo-release does so little](#why-cargo-release-does-so-little).

## Branch strategy

Feature development happens on `main`. Each major version gets a long-lived
`release/X.x` branch (created from the first release tag of that major) for
bug fixes and small enhancements without picking up feature work.

**Backport policy** — fixes are applied (when feasible) to:

| Branch            | Description                          |
|-------------------|--------------------------------------|
| `release/X.x`     | Current major — always patched       |
| `release/(X-1).x` | Previous major — always patched      |

Fix in the **oldest applicable branch** first, then merge forward through the
chain to carry the fix (and its CHANGELOG entry) into newer branches
automatically. Only skip a backport when the fix does not apply to an older
branch — document the skip in the PR description.

**Example:** a fix that applies to major 1, major 2, and main:

1. Land fix on `release/1.x`
2. Merge `release/1.x` → `release/2.x`
3. Merge `release/2.x` → `main`

The CHANGELOG entry written on `release/1.x` propagates forward via the merges
while it still lives under `## [Unreleased]` — no cherry-picking needed. Once a
branch **cuts a release**, that entry is frozen under a versioned heading, and
the cross-listing rule below takes over.

**Do not manually cherry-pick or re-apply the fix to newer branches.** The
`forward-merge-release` workflow does this automatically after every push to a
release branch. It merges each branch into the next one up to `main`, and it
resolves the conflicts that every forward-merge produces (the generated
`website/docs/changelog.md`, the lockfiles, and the version in the `Cargo.toml`
files). It never pushes to a target. It opens a `forward-merge/<source>-to-<target>`
pull request and enables auto-merge on it, because branch protection rejects a direct
push. If a merge hits any other conflict, the run fails and the
chain stops: merge the source into the target by hand, as the error says. Don't
work around it by applying the change twice. An old `forward-merge/` branch that
has no open PR and holds only workflow-written commits is reset to a fresh merge
instead, and the run log names the old tip.

**Docs, changelog, and forward-merge commits don't need a branch or PR — on a
`release/X.x` branch _or_ `main`.** The feature-branch + PR rule exists to gate
_code_ changes. The following can be edited, committed, and pushed **directly**
to `release/X.x` or `main`:

- Documentation updates — `docs/`, `README.md`, `RELEASING.md`, `AGENTS.md`, and
  the like.
- Changelog reconciling and entry edits — `CHANGELOG-*.md` (including the
  forward-merge cross-listing this file describes).
- Resolving a forward-merge — the `forward-merge-release` merge commit and any
  conflict resolution it needs (see below), which by definition lands on the
  target branch directly.

Code changes still go through a branch + PR.

### Which `CHANGELOG-N.md` file an entry goes in

There is one changelog file per major version (`CHANGELOG-1.md`, `CHANGELOG-2.md`,
…). **The file is chosen by the version the change will ship in, not by the
branch you happen to be on.** `release/X.x` accumulates patch and minor work
under `CHANGELOG-X.md`'s `[Unreleased]`; `main` accumulates next-major work under
`CHANGELOG-(X+1).md`'s `[Unreleased]`. Both files can have an open
`[Unreleased]` section at the same time, and that is the normal steady state.

Putting a breaking change into `CHANGELOG-X.md` because that's the file `main`
already had is the mistake this section exists to prevent: it advertises a
breaking change under the current major, and `cargo release` would then roll it
into a patch or minor heading.

When `main` first takes a change targeted at the next major, create its
changelog file:

1. Copy the preamble from the current major's file (the `markdownlint-disable`
   comment, `# Changelog`, and the Keep a Changelog / SemVer note).
2. Use a `<!-- (X+1).0 next-header -->` marker — `roll-changelog.sh` seeds each
   new `[Unreleased]` directly below it.
3. Add `## [Unreleased] - ReleaseDate`, then a `<!-- next-url -->` marker with an
   `[Unreleased]: <repo>/compare/v<newest-tag>...HEAD` line below it.

No wiring is needed beyond the file itself: `scripts/roll-changelog.sh` targets
`CHANGELOG-<major>.md` for the version being released (#1003), and
`scripts/sync-changelog-doc.sh` plus `tests/it/docs_sync.rs` discover
`CHANGELOG-*.md` dynamically and emit each as a `## Version N.x` section on the
docs site, newest major first.

A fix that applies to the current major still lands on `release/X.x` in
`CHANGELOG-X.md` and forward-merges from there — it is not re-listed in the
next-major file. Only changes that cannot ship on the current major (breaking
changes, removals) belong in `CHANGELOG-(X+1).md`.

### Forward-merged fixes appear in every release that ships them

A fix lands once (on the oldest branch) but **ships in a separate release on
every branch it reaches**. Each of those releases is a distinct version with its
own changelog section, and a user reading any one of them must see the fix that
shipped in it. So:

> **Rule:** When a release inherits a fix via forward-merge, that fix's entry
> must appear under that release's version heading too — referencing the oldest
> version it was first fixed in.

This is _not_ the duplicate-entry case the workflow avoids. Forward-merge keeps
the entry flowing **while it sits in `[Unreleased]`**. The gap appears later:
the older branch cuts its release first (entry freezes under, say, `[1.0.13]`),
then weeks later the newer branch cuts _its_ release — and the fix, long since
merged into its code, is invisible in the new version's section because the
entry froze on the older branch.

When cutting a release on a newer branch, check what forward-merged in since its
last tag (`git log --no-merges <lasttag>..HEAD`) and add an entry for any
user-facing fix that originated downstream, attributing the origin:

```markdown
## [2.0.4]

### Fixed

- Fix `llmenv plugin-sync` dropping object-form marketplace sources
  (originally fixed in 1.0.13)
```

The `(originally fixed in X.Y.Z)` back-reference tells the user the fix is not
new behavior unique to this line — it is the same fix that shipped earlier on an
older release line, now also in this version. Reference the **oldest** version
that carried it, not the immediately-preceding branch.

**No automation enforces this — so check on every changelog edit.** Nothing
triggers a docs update when a forward-merge lands, so the cross-listing can only
be caught by hand. Make it a reflex: **any time you modify the changelog** (not
only when cutting a release), first reconcile against what has forward-merged in:

```bash
# What landed since this branch's last tag, and from where?
git log --no-merges <last-tag>..HEAD
# What user-facing entries exist on the older line that aren't here yet?
git show origin/release/<older-major>.x:CHANGELOG-<older-major>.md
```

Add any missing user-facing fix to the appropriate section with its
`(originally fixed in X.Y.Z)` back-reference before finishing your edit. A
changelog edit that ignores an unlisted forward-merged fix is incomplete.

### Keep CI-only and internal changes out of the changelog

The changelog is for **users of the released binary**, not contributors. Per
[Keep a Changelog](https://keepachangelog.com/), omit anything with no
user-facing effect:

- CI/CD and GitHub Actions workflow changes (including the
  `forward-merge-release` workflow itself)
- test-only changes and internal refactors
- `examples/` config tweaks (illustrative, not shipped in the binary)
- dependency bumps that don't change behavior — a security bump for an advisory
  that isn't reachable from llmenv's own code is still omitted; note it in the
  PR description, not the changelog

When in doubt, ask: _would someone running the released binary notice or care?_
If not, leave it out. This applies retroactively to `[Unreleased]` — strip such
entries before cutting a release rather than freezing them under a version.

### Keep entries short

A sentence or two — what changed and why it matters to a user, not an
exhaustive description of the implementation. Full detail belongs in
`website/docs/`; link a feature-sized entry to its docs page
(`https://phaedrus1992.github.io/llmenv/docs/<page>[#anchor]`) instead of
restating that detail inline. See AGENTS.md's "Versioning, Changelog &
Releases" section.

### Creating a release branch

After tagging the first release of a new major (e.g. `v2.0.0`), branch
immediately from that tag so the branch starts at exactly what was released:

```bash
git checkout -b release/2.x v2.0.0
git push -u origin release/2.x
```

The same `release/X.x` branch hosts all subsequent patch and minor releases
within that major (2.0.1, 2.1.0, …). A new branch is only created when the
major increments.

### Cutting a patch or minor release from a release branch

`release/X.x` requires status checks before a change lands.
So the bump goes through a short-lived `chore/release-<version>` branch cut from `release/X.x`.
Its PR targets `release/X.x`.
On the prep branch and before the bump, review `[Unreleased]` as step 1 of [Cutting a release](#cutting-a-release) says.
Do not run the `main` commands of step 1.
Then write the release summary as step 1a says.

```bash
git switch release/2.x && git pull
git switch -c chore/release-2.0.1
cargo release patch --workspace            # dry run: checks the changelog, writes nothing
cargo release patch --workspace --execute  # bump all crates + roll CHANGELOG + commit
git push -u origin HEAD
gh pr create --base release/2.x --fill
# After merge, tag the merge commit on release/2.x:
git switch release/2.x && git pull
git tag -a "v2.0.1" -m "v2.0.1"
git push origin "v2.0.1"
```

Use `cargo release minor --workspace` instead of `patch` when the accumulated changes on
`release/X.x` warrant a minor bump (e.g. `2.0.x` → `2.1.0`).

After the patch tag is pushed, merge forward into the next release branch (or
`main`) so the fix and its CHANGELOG entry propagate.

## One-time setup

```bash
cargo install cargo-release@1.1.2
```

Repo prerequisites (already in place, listed so they are not forgotten):

- **A crates.io trusted publisher** for each published crate (`llmenv`,
  `llmenv-util`, `llmenv-paths`, `llmenv-git`, `llmenv-config`), naming this
  repo and `release.yml`. The `publish-crate` job gets a short-lived token from
  crates.io. Without a trusted publisher, the tag build fails at publish.
- **`HOMEBREW_TAP_TOKEN`** secret — used by the `update-homebrew` job.
- The crate name **`llmenv`** must be owned by the publishing account on
  crates.io. The first publish claims it; confirm it is available beforehand.

## Cutting a release

`main` is protected (PR-only), so the version-bump commit lands through a PR and
the tag is cut on the merged commit.

### 1. Verify the changelog and prepare the bump on a branch

Before running `cargo release`, verify every user-facing change since the last
tag is listed under `[Unreleased]`. Check for and remove any CI-only, test-only,
or internal-only entries that don't affect users of the released binary.

```bash
git switch main && git pull
git log --no-merges <last-tag>..HEAD  # review what landed; compare against the changelog
git switch -c chore/release-<next-version>
cargo release <minor|major> --workspace            # dry-run preview (default)
cargo release <minor|major> --workspace --execute  # apply: bump all crates + roll CHANGELOG, commit
```

For pre-releases, use `--version` instead of `minor`/`major`:

```bash
cargo release 3.0.0-rc.1 --workspace        # dry-run
cargo release 3.0.0-rc.1 --workspace --execute
```

`cargo release --workspace` bumps all workspace crates to the same version,
turns the `[Unreleased]` CHANGELOG section into a dated `[<version>]` section,
re-seeds a fresh `[Unreleased]` + compare link, and makes one
`chore(release): <version>` commit. The `--workspace` flag is required — without
it only the root crate is bumped, leaving sub-crates at the old version.
The `pre-release-hook` in `release.toml` runs `scripts/roll-changelog.sh` and `scripts/sync-changelog-doc.sh`.
So the commit also changes `Cargo.lock`, each crate's `Cargo.toml`, and the generated `website/docs/changelog.md`.
The new crate versions in `Cargo.lock` make both attribution files stale.
After the bump, run `scripts/gen-attribution.sh` and commit `THIRD-PARTY-LICENSES.md` and `website/docs/third-party-licenses.md`.

Then run `scripts/publish-check.sh` on the release branch.
It fails when a crate lists itself as a dependency with a version.
It also fails when `cargo publish --workspace --dry-run` cannot package a crate.
Fix the cause before the tag, because a failed publish leaves some crates on crates.io and others not (#3936).
The `publish-check` job of CI runs the same script on every pull request that changes a Cargo manifest.
That job is not a required status check, so `release.yml` runs the script again before the first upload.

### 1a. Write the release summary

Before the bump, write a prose summary at the top of `[Unreleased]`, above the first `###` section.
The summary tells a reader what the release delivers without the full entry list.
It moves with the entries into the versioned section when `cargo release` rolls the changelog.

The example below shows the shape: opening sentences, then one bold-led paragraph for each category.

- Put one sentence on each line, and end each sentence with the issue numbers it covers.
- Cover the major changes only. The `###` sections keep the full list.
- Name each breaking change in the summary too, not only in its `**BREAKING:**` entry.

```markdown
## [Unreleased] - ReleaseDate

3.12.2 is a bug-fix release for 3.12.1.
It makes the task commit gate harder to slip past, and replaces a set of silent failures with errors that name the problem.

**Task tracker.**
`llmenv task` refuses to act on another session's task unless you pass `--other-session` (#2584, #2591).

### Fixed

- ...
```

### 2. PR and merge

```bash
git push -u origin HEAD
gh pr create --fill
# ... review, then merge to main
```

### 3. Tag the merged commit

After the PR merges, tag the resulting `main` commit and push the tag. **This is
what triggers the release.**

```bash
git switch main && git pull
git tag -a "v<version>" -m "v<version>"
git push origin "v<version>"
```

### 4. Watch the release

```bash
RUN_ID="$(gh run list --workflow release.yml --branch "v<version>" --limit 1 --json databaseId --jq '.[0].databaseId')"
gh run watch "$RUN_ID" --exit-status
```

`--exit-status` makes the watch exit non-zero when the run fails. Without it, a failed publish looks like a success.

CI publishes to crates.io, creates the GitHub Release, and updates Homebrew. The
crates.io publish runs exactly once per tag — re-pushing an existing tag will
fail at publish because that version already exists on the registry.

Before cutting the tag, confirm the changelog is complete for the version
you're shipping — every user-facing change since the last tag must be listed
under its `[Unreleased]` section. This applies equally to pre-releases (see below).

Also confirm that the release binary refuses `llmenv task done` on an unstarted task (#2416). The
integration test `done_without_start_is_refused_and_force_completes_it` in `tests/it/task_cli.rs` runs
that against the built binary, so a green `cargo nextest run` on the tagged commit is the check. An
installed alpha that predates the fix would hide the refusal.

### 5. Close the milestone and move remaining issues

After the release tag is pushed and CI completes:

1. **Move any open issues** from the released milestone (e.g. `v3.3.0`) to the
   next one (e.g. `v3.4.0`). Create the next milestone if it doesn't exist yet:

   ```bash
   gh api repos/:owner/:repo/milestones -f title="vX.Y" -f description="<theme>"
   ```

2. **Close the released milestone:**

   ```bash
   gh issue list --milestone "vX.Y.Z" --state open -L 100 --json number --jq '.[].number' \
     | xargs -I{} gh issue edit {} --milestone "vX.Y+1"
   gh api -X PATCH repos/:owner/:repo/milestones/<number> -f state=closed
   ```

This prevents the milestone view from showing completed releases as open with
stale issue counts, and keeps planned work tracking against a live target.

## Pre-releases (RC, beta, alpha)

Pre-releases use standard semantic versioning format: `v3.0.0-rc.1`, `v3.0.0-beta.1`, `v3.0.0-alpha.1`.

Follow the same release process as a stable release, but **tag the prerelease version
instead** of the stable version. The suffix (anything after a `-` in the version) signals to the
release pipeline:

1. **GitHub Release** — marked as a prerelease, not as the latest release, so
   `/releases/latest` keeps pointing at the last stable version. Users can still
   access the prerelease via GitHub's prerelease filter or direct link, but
   third-party tools checking for latest won't auto-upgrade to an RC.
2. **crates.io** — prerelease versions publish normally (semver.org support is
   native). Users opting into the prerelease add `=3.0.0-rc.1` (with `=` pinning,
   not `^` range) to `Cargo.toml` to depend on it.
3. **Homebrew** — prerelease versions skip the Homebrew tap update entirely. Users
   testing a prerelease download the binary directly from the GitHub Release. No
   separate `--devel` formula or versioned tap formula exists today; document in
   your RC announcement that prerelease testers use `curl` / direct release downloads
   rather than Homebrew.

**Example RC workflow:**

```bash
git switch main && git pull
cargo release 3.0.0-rc.1 --workspace        # dry-run preview (bumps to RC)
cargo release 3.0.0-rc.1 --workspace --execute  # apply: bump all crates + CHANGELOG + commit
git push -u origin HEAD
gh pr create --fill  # Create PR w/ title "chore(release): 3.0.0-rc.1"
# After merge:
git switch main && git pull
git tag -a "v3.0.0-rc.1" -m "v3.0.0-rc.1"   # Prerelease tag
git push origin "v3.0.0-rc.1"
gh run watch "$(gh run list --workflow release.yml --branch v3.0.0-rc.1 --limit 1 \
  --json databaseId --jq '.[0].databaseId')" --exit-status   # Release workflow executes
```

After the RC test period:

1. Decide what patches/fixes are needed post-RC.
2. Apply them to `main` (on a feature branch + PR, as usual).
3. Tag the final stable version (`v3.0.0`, not another `-rc.2`) on the post-RC commit.

If the post-RC changes are substantial, consider a second RC (`v3.0.0-rc.2`) before cutting stable.

### Changelog management for pre-releases

Pre-releases get the same changelog treatment as stable releases — their
changes matter to testers and should be visible on the release page.

**1. Every pre-release gets its own changelog section.** Cut from
`[Unreleased]` at tag time, same as a stable release. The section stays in the
file permanently; pre-release sections are not deleted when the final release
ships. `cargo-release` skips `pre-release-replacements` for pre-release suffix
versions (it treats `-rc.1` as not-yet-stable and won't roll the changelog),
so `scripts/roll-changelog.sh` — called from the `pre-release-hook`
in `release.toml` — does the same replacements manually.

**2. The GitHub Release body carries the actual changelog** — not a placeholder.
After tagging, edit the release with the content from the new changelog
section. The `## Binary Checksums` block added by CI stays; replace the
placeholder text above it. Unwrap the hard line breaks so each bullet point is
a single flowing paragraph — the fixed-width formatting in the changelog is
for source readability, not the release page.

**3. On final release, roll up the beta/RC sections into a high-level summary.**
The final `X.Y.0` changelog section should be an abstracted, readable summary
of what the release line delivers — not a concatenation of every sub-release's
granular entries. The individual beta/RC sections remain in the file for
traceability; the final section is the curated version for new adopters reading
the changelog top-down. This is a manual editorial step, not automated.

**4. Breaking changes are always called out explicitly** in changelog entries,
regardless of release stage. Any `### Changed` or `### Removed` entry that
breaks backward compatibility must carry a `**BREAKING:**` prefix so testers
and release-note readers can spot it immediately.

## Why cargo-release does so little

`cargo-release` is fully capable of tagging, pushing, and publishing. We disable
all three deliberately:

- **`publish = false`** — crates.io publishing is owned by the `publish-crate`
  job in `release.yml`. If `cargo release` also published, every release would
  attempt to publish twice.
- **`tag = false` / `push = false`** — `main` is protected, so the bump commit
  must go through a PR. Tagging on the prep branch would point the tag at a
  commit that is not on `main` after merge. Cutting the tag on the merged commit
  (step 3) keeps the `v*` tag pointing at exactly what shipped.

If branch protection is ever lifted for the maintainer, `release.toml` can be
switched to `tag = true` / `push = true` for a single-command release.

## Security of the release trigger

The release is fired by the `v*` tag, and `release.yml` gives the crates.io trusted-publishing
identity and `HOMEBREW_TAP_TOKEN` to whatever commit that tag points at. Two protections
keep an attacker from pushing a malicious tag straight to a publish:

- **`main` is branch-protected** so release content lands through review.
- **Add a tag protection rule for `v*`** (repo Settings → Tags) so only
  maintainers can create release tags.

If either protection is ever lifted, **rotate `HOMEBREW_TAP_TOKEN` and review the
crates.io trusted-publisher settings** — a contributor who can push a `v*` tag or
an arbitrary `main` commit can otherwise publish under the project's crates.io
identity and Homebrew credentials.

## The 1.0.0 release

1.0.0 is already prepared on `main`: `Cargo.toml` is at `1.0.0` and the changelog
has a dated `[1.0.0]` section. To publish it, run **step 3** above with
`v1.0.0` — no `cargo release` run is needed for this first release. Every release
after 1.0.0 uses the full flow.
