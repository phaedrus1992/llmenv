#!/usr/bin/env bash
# Derive website/docs/changelog.md from per-major-version CHANGELOG-*.md files.
#
# Run this whenever a CHANGELOG-*.md changes and commit both files together.
# The CI test in tests/it/docs_sync.rs fails if they drift.
set -euo pipefail

if [[ "${DRY_RUN:-}" == "true" ]]; then
  echo "Skipping (dry-run)."
  exit 0
fi

cd "$(dirname "$0")/.."

# Built in a temp file and moved into place only on success, so a failure
# partway through (find/sort below, or perl further down) leaves the real
# website/docs/changelog.md untouched instead of truncated to just the
# frontmatter.
OUT="$(mktemp)"
trap 'rm -f "$OUT" "${CHANGELOG_LIST:-}"' EXIT

cat > "$OUT" << 'FRONTMATTER'
---
id: changelog
title: Changelog
slug: /changelog
sidebar_label: Changelog
---

{/* GENERATED FILE — do not edit by hand. Regenerate with `scripts/sync-changelog-doc.sh`. */}

FRONTMATTER

# Concatenate CHANGELOG-*.md newest-first, stripping reference-link
# footers, versioned next-header sentinel lines, and preamble text
# (everything before the first `## [` section header) from files 2+,
# so the combined output has only one preamble.
#
# Discovers CHANGELOG-N.md files dynamically — no hardcoded list.
#
# Captured to a temp file (not streamed via `< <(find | sort)`) so `set -e`
# sees a `find` or `sort` failure: a process substitution's exit status is
# invisible to the while/read loop consuming it, so either command failing
# would otherwise run the loop over whatever partial output happened to
# exist and silently regenerate an incomplete changelog. A temp file (not a
# plain variable) because the list is NUL-delimited, and bash string
# variables can't hold embedded NUL bytes.
CHANGELOG_LIST="$(mktemp)"
if ! find . -maxdepth 1 -name 'CHANGELOG-*.md' -print0 \
    | sort -t- -k2 -n -r -z > "$CHANGELOG_LIST"; then
  echo "::error::failed to list CHANGELOG-*.md files" >&2
  exit 1
fi

first=true
while IFS= read -r -d '' f; do
  f="${f#./}"
  # The version heading and the numeric sort both need a number after the prefix. Any other name
  # would give a wrong heading, so it stops the run (#4320).
  case "$f" in
    CHANGELOG-[0-9]*.md) ;;
    *)
      echo "::error::$f does not start with a number after CHANGELOG-, as in CHANGELOG-3.md. Rename it, or remove it." >&2
      exit 1
      ;;
  esac
  # Skip placeholder files with no actual changelog sections
  if ! grep -q '^## \[' "$f" 2>/dev/null; then
    continue
  fi

  v="${f#CHANGELOG-}"
  v="${v%.md}"

  if [[ "$first" == "true" ]]; then
    first=false
    # First file: keep preamble, insert ## Version N.x after it
    V="$v" perl -0777 -pe '
      s/<!--\s*next-url\s*-->.*$//ms;
      s/^<!--\s*[\d.]+\s+next-header\s*-->\n//mg;
      s/\n+(?=## \[)/\n\n## Version $ENV{V}.x\n\n/ms;
      s/^\n+//;
      s/\n+$/\n/;
    ' "$f" >> "$OUT"
  else
    {
      echo ""
      echo "## Version ${v}.x"
      echo ""
    } >> "$OUT"
    # Subsequent files: strip preamble, footer + sentinels
    perl -0777 -pe '
      s/<!--\s*next-url\s*-->.*$//ms;
      s/^.*?\n(?=## \[)//s;
      s/^<!--\s*[\d.]+\s+next-header\s*-->\n//mg;
      s/^\n+//;
      s/\n+$/\n/;
    ' "$f" >> "$OUT"
  fi
done < "$CHANGELOG_LIST"

mv "$OUT" website/docs/changelog.md
echo "Done. website/docs/changelog.md regenerated."
