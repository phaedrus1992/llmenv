#!/usr/bin/env bash
# Usage: scripts/shell-lint.sh [--help] [FILE...]
#
# Run `shfmt -d` and `shellcheck` on the shell scripts FILE..., or on every tracked `*.sh` file
# when no FILE is given. The commit hook and the CI job both run this script, so the two checks
# cannot drift. `shfmt` reads its style from `.editorconfig`.
#
# Exit status: 0 when both tools pass, 1 when either reports a finding, 2 on a usage error or a
# missing tool.
set -euo pipefail

usage() {
  sed -n '2,9p' "$0" | sed 's/^# \{0,1\}//'
}

for arg in "$@"; do
  case "$arg" in
    -h | --help)
      usage
      exit 0
      ;;
    -*)
      echo "shell-lint: unknown option '$arg'. Run with --help." >&2
      exit 2
      ;;
  esac
done

for tool in shfmt shellcheck; do
  if ! command -v "$tool" >/dev/null 2>&1; then
    echo "shell-lint: '$tool' is not on PATH. Install it, for example with 'brew install $tool'." >&2
    exit 2
  fi
done

files=("$@")
if [[ ${#files[@]} -eq 0 ]]; then
  root="$(git rev-parse --show-toplevel)"
  cd "$root"
  while IFS= read -r file; do
    files+=("$file")
  done < <(git ls-files '*.sh')
fi

if [[ ${#files[@]} -eq 0 ]]; then
  exit 0
fi

status=0
shfmt -d "${files[@]}" || status=1
shellcheck "${files[@]}" || status=1
exit "$status"
