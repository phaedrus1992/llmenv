#!/usr/bin/env bash
# Tests for scripts/shell-lint.sh (#4337).
# Needs shfmt and shellcheck on PATH, so the shell-lint CI job runs it.
# Run: bash scripts/tests/shell-lint.sh
set -uo pipefail

REPO="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
LINT="$REPO/scripts/shell-lint.sh"

SCRATCH="$(mktemp -d)"
if [[ -z "$SCRATCH" || ! -d "$SCRATCH" ]]; then
  echo "harness: mktemp -d failed" >&2
  exit 1
fi
trap 'trash "$SCRATCH" 2>/dev/null || true' EXIT
# shfmt reads the style of a file from the .editorconfig above it.
cp "$REPO/.editorconfig" "$SCRATCH/.editorconfig"

PASS=0
FAIL=0
check() {
  local name="$1" want="$2" got="$3"
  if [[ "$want" == "$got" ]]; then
    PASS=$((PASS + 1))
    echo "PASS: $name"
  else
    FAIL=$((FAIL + 1))
    echo "FAIL: $name (want exit $want, got exit $got)"
  fi
}

run() {
  bash "$LINT" "$@" >"$SCRATCH/out" 2>&1
  echo $?
}

cat >"$SCRATCH/good.sh" <<'FIXTURE'
#!/usr/bin/env bash
set -euo pipefail
if true; then
  echo ok
fi
FIXTURE
cat >"$SCRATCH/indent.sh" <<'FIXTURE'
#!/usr/bin/env bash
set -euo pipefail
if true; then
        echo ok
fi
FIXTURE
cat >"$SCRATCH/unquoted.sh" <<'FIXTURE'
#!/usr/bin/env bash
set -euo pipefail
echo $1
FIXTURE
cat >"$SCRATCH/case.sh" <<'FIXTURE'
#!/usr/bin/env bash
set -euo pipefail
case "$1" in
  a)
    echo a
    ;;
esac
FIXTURE
cat >"$SCRATCH/case-flat.sh" <<'FIXTURE'
#!/usr/bin/env bash
set -euo pipefail
case "$1" in
a)
  echo a
  ;;
esac
FIXTURE

check "a formatted, clean file passes" 0 "$(run "$SCRATCH/good.sh")"
check "a mis-indented file fails shfmt" 1 "$(run "$SCRATCH/indent.sh")"
check "an unquoted variable fails shellcheck" 1 "$(run "$SCRATCH/unquoted.sh")"
check "an indented case arm passes" 0 "$(run "$SCRATCH/case.sh")"
check "a flat case arm fails" 1 "$(run "$SCRATCH/case-flat.sh")"
check "one bad file among good files fails" 1 "$(run "$SCRATCH/good.sh" "$SCRATCH/indent.sh")"
check "a missing file is a tool failure, not a finding" 2 "$(run "$SCRATCH/none.sh")"

# With no FILE, the script reads the tracked files of the repository it runs in.
REPO_COPY="$SCRATCH/repo"
mkdir -p "$REPO_COPY/bin" && cp "$SCRATCH/.editorconfig" "$REPO_COPY/"
git -C "$REPO_COPY" init -q
run_in_repo() {
  (cd "$REPO_COPY" && bash "$LINT" >"$SCRATCH/out" 2>&1)
  echo $?
}
check "a repository with no shell script is an error" 2 "$(run_in_repo)"
cp "$SCRATCH/indent.sh" "$REPO_COPY/bin/tool"
git -C "$REPO_COPY" add -A
check "a file with no .sh suffix is not selected" 2 "$(run_in_repo)"
cp "$SCRATCH/indent.sh" "$REPO_COPY/bin/bad.sh"
git -C "$REPO_COPY" add -A
check "a tracked .sh file with a finding fails" 1 "$(run_in_repo)"
cp "$SCRATCH/good.sh" "$REPO_COPY/bin/bad.sh"
check "a tracked .sh file that is clean passes" 0 "$(run_in_repo)"
check "a directory that is not a repository is an error" 2 \
  "$(cd "$SCRATCH" && { bash "$LINT" >"$SCRATCH/out" 2>&1 || echo $?; })"

check "--help exits 0" 0 "$(run --help)"
check "an unknown option is a usage error" 2 "$(run --bogus)"

if ! grep -q 'shfmt' <<<"$(bash "$LINT" --help)"; then
  FAIL=$((FAIL + 1))
  echo "FAIL: --help names shfmt"
else
  PASS=$((PASS + 1))
  echo "PASS: --help names shfmt"
fi

(cd "$REPO" && bash "$LINT" >"$SCRATCH/out" 2>&1)
check "every tracked shell script passes" 0 "$?"

echo "$PASS passed, $FAIL failed"
[[ "$FAIL" -eq 0 ]]
