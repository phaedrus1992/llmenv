#!/usr/bin/env bash
# Tests for scripts/mutants-plan.sh (#2413). Build a scratch repo with an
# origin branch, stub `cargo mutants --list`, and check the printed plan.
# Run: bash .github/workflows/__tests__/mutants-plan.sh
set -uo pipefail

WORKFLOWS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PLAN="$(cd "$WORKFLOWS_DIR/../.." && pwd)/scripts/mutants-plan.sh"

SCRATCH="$(mktemp -d)"
if [[ -z "$SCRATCH" || ! -d "$SCRATCH" ]]; then
  echo "harness: mktemp -d failed" >&2
  exit 1
fi
trap 'trash "$SCRATCH" 2>/dev/null || true' EXIT

mkdir -p "$SCRATCH/bin" "$SCRATCH/work" || exit 1
# The stub prints $FAKE_MUTANTS lines, one per mutant.
cat >"$SCRATCH/bin/cargo" <<'STUB'
#!/usr/bin/env bash
for ((i = 0; i < ${FAKE_MUTANTS:-0}; i++)); do echo "src/lib.rs:$i: mutant"; done
if [[ -n "${FAKE_LIST_EXIT:-}" ]]; then
  echo "error: cargo-mutants list failed" >&2
  exit "$FAKE_LIST_EXIT"
fi
STUB
chmod +x "$SCRATCH/bin/cargo"
export PATH="$SCRATCH/bin:$PATH"

cd "$SCRATCH/work" || exit 1
git init -q -b main . || exit 1
git config user.email t@example.com
git config user.name t
git config commit.gpgsign false
echo base >README.md
git add README.md
git commit -qm base
git update-ref refs/remotes/origin/main HEAD
echo 'fn main() {}' >lib.rs
git add lib.rs
git commit -qm change

PASS=0
FAIL=0
check() {
  local name="$1" want="$2" got="$3"
  if [[ "$want" == "$got" ]]; then
    PASS=$((PASS + 1))
    echo "PASS: $name"
  else
    FAIL=$((FAIL + 1))
    echo "FAIL: $name"
    echo "  want: $want"
    echo "  got:  $got"
  fi
}

out="$(FAKE_MUTANTS=13 bash "$PLAN" main --per-shard 6 2>/dev/null)"
check "13 mutants, 6 per shard: three shards" "shards=3" "$(sed -n 1p <<<"$out")"
check "labels are one-based" \
  'matrix=["1/3","2/3","3/3"]' \
  "$(sed -n 2p <<<"$out")"

out="$(FAKE_MUTANTS=0 bash "$PLAN" main 2>/dev/null)"
check "zero mutants: no shards" "shards=0" "$(sed -n 1p <<<"$out")"
check "zero mutants: empty matrix" "matrix=[]" "$(sed -n 2p <<<"$out")"

out="$(FAKE_MUTANTS=100 bash "$PLAN" main --per-shard 6 --max-shards 2 2>/dev/null)"
check "max-shards caps the label total" \
  'matrix=["1/2","2/2"]' \
  "$(sed -n 2p <<<"$out")"

err="$(FAKE_LIST_EXIT=1 bash "$PLAN" main 2>&1 >/dev/null)"
status=$?
check "a failing cargo mutants --list fails the plan" "1" "$status"
check "the failure shows the cargo stderr" "1" "$(grep -c 'cargo-mutants list failed' <<<"$err")"

# A forward-merge PR carries code that earlier PRs already checked (#4073), so it has no shards,
# even with many mutants, and the plan never runs cargo mutants for it.
FM=forward-merge/release/3.x-to-release/4.x
out="$(FAKE_MUTANTS=500 FAKE_LIST_EXIT=1 bash "$PLAN" main --head-ref "$FM" --same-repo 2>/dev/null)"
status=$?
check "forward-merge: the plan succeeds" "0" "$status"
check "forward-merge: no shards" "shards=0" "$(grep '^shards=' <<<"$out")"
check "forward-merge: empty matrix" "matrix=[]" "$(grep '^matrix=' <<<"$out")"
# stdout is appended to GITHUB_OUTPUT, so it holds the two output lines and nothing else.
check "forward-merge: stdout is only the two output lines" "2" "$(wc -l <<<"$out" | tr -d ' ')"
err="$(bash "$PLAN" main --head-ref "$FM" --same-repo 2>&1 >/dev/null)"
check "forward-merge: the reason is on stderr" "1" "$(grep -c 'is a forward-merge' <<<"$err")"
check "forward-merge: a notice annotation is on stderr" "1" "$(grep -c '^::notice title=mutants check skipped' <<<"$err")"

# The skip needs the whole shape and the same repository. Anything else gets the normal plan.
for case in \
  "fork|$FM|no" \
  "prefix only|forward-merge/anything|yes" \
  "no target|forward-merge/release/3.x|yes" \
  "other prefix|feat/forward-merge/release/3.x-to-release/4.x|yes" \
  "trailing text|forward-merge/release/3.x-to-release/4.x-extra|yes"; do
  IFS='|' read -r label ref same <<<"$case"
  flags=(--head-ref "$ref")
  [[ "$same" == yes ]] && flags+=(--same-repo)
  out="$(FAKE_MUTANTS=13 bash "$PLAN" main --per-shard 6 "${flags[@]}" 2>/dev/null)"
  check "not skipped, $label" "shards=3" "$(grep '^shards=' <<<"$out")"
done

out="$(FAKE_MUTANTS=13 bash "$PLAN" main --per-shard 6 2>/dev/null)"
check "no head ref: a normal PR still gets shards" "shards=3" "$(sed -n 1p <<<"$out")"

bash "$PLAN" main --head-ref 'bad;name' --same-repo >/dev/null 2>&1
check "a head ref with odd characters is a setup error" "2" "$?"

echo "$PASS passed, $FAIL failed"
[[ "$FAIL" -eq 0 ]]
