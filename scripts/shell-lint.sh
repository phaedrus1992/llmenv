#!/usr/bin/env bash
# Usage: scripts/shell-lint.sh [--help] [FILE...]
#
# Run `shfmt -d` and `shellcheck` on the shell scripts FILE..., or on every tracked `*.sh` file
# when no FILE is given. The commit hook selects files by the same `.sh` suffix, so the hook and the
# CI job check the same set. `shfmt` reads its style from the `[*.sh]` section of `.editorconfig`,
# which a file with no `.sh` suffix does not match.
#
# Exit status: 0 when both tools pass, 1 when either reports a finding, 2 on a usage error, a
# missing tool, a tool failure, or no shell script to check.
set -euo pipefail

for arg in "$@"; do
  case "$arg" in
    -h | --help)
      sed -n '2,10p' "$0" | sed 's/^# \{0,1\}//'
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
  # A failed command in a substitution does not stop the script, so each step checks its status.
  root="$(git rev-parse --show-toplevel)" || {
    echo "shell-lint: this is not a git repository. Run it inside one, or pass FILE arguments." >&2
    exit 2
  }
  cd "$root"
  listing="$(git ls-files '*.sh')" || {
    echo "shell-lint: 'git ls-files' failed in $root. Fix the repository error above." >&2
    exit 2
  }
  if [[ -z "$listing" ]]; then
    echo "shell-lint: no tracked '*.sh' file in $root. Pass FILE arguments to check another file." >&2
    exit 2
  fi
  while IFS= read -r file; do
    files+=("$file")
  done <<<"$listing"
fi

# Exit 1 is a finding for both tools. Any other non-zero exit is a tool failure.
status=0
for tool in shfmt shellcheck; do
  rc=0
  if [[ "$tool" == shfmt ]]; then
    shfmt -d "${files[@]}" || rc=$?
  else
    shellcheck "${files[@]}" || rc=$?
  fi
  if [[ "$rc" -gt 1 ]]; then
    echo "shell-lint: $tool failed with exit $rc. Fix the error above." >&2
    exit 2
  fi
  [[ "$rc" -eq 0 ]] || status=1
done
exit "$status"
