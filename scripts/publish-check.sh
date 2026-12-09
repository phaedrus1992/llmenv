#!/usr/bin/env bash
# Fail before a release when a workspace crate cannot be published to crates.io.
#
# Usage:
#   scripts/publish-check.sh [--help]
#
# Two checks run in order:
#   1. No package lists itself as a dependency with a version (scripts/publish_check.py).
#      This is the cause that stopped the v3.14.0 release (#3936). The message names the
#      package, which the cargo error of check 2 does not.
#   2. `cargo publish --workspace --dry-run --no-verify` packages each crate in publish
#      order. Cargo resolves a dependency on a workspace crate that is not on the registry
#      yet to the local copy, so the check works before the first publish of a version.
#
# --no-verify skips the build of each packaged crate, because the test and clippy jobs
# build the same code. --allow-dirty is not passed: run this on a clean tree.
#
# stdout: nothing. stderr: one diagnostic for each failure. Exit 0 when both checks pass.
set -euo pipefail

if [[ "${1:-}" == "--help" || "${1:-}" == "-h" ]]; then
  sed -n '2,/^set -euo/p' "$0" | sed '$d' | sed 's/^# \{0,1\}//'
  exit 0
fi
if [[ $# -gt 0 ]]; then
  echo "publish-check.sh: unexpected argument '$1'. Fix: run it with no argument, or --help." >&2
  exit 2
fi

cd "$(dirname "$0")/.."

echo "publish-check: looking for a package that depends on itself with a version" >&2
cargo metadata --no-deps --format-version 1 | python3 scripts/publish_check.py

echo "publish-check: packaging every workspace crate in publish order (dry run)" >&2
cargo publish --workspace --dry-run --no-verify
