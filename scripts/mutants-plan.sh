#!/usr/bin/env bash
# Usage: scripts/mutants-plan.sh <base-ref> [--per-shard N] [--max-shards N] [--forward-merge]
#
# Plan the in-diff mutation run for a pull request (#2189). Print two lines on
# stdout, ready to append to $GITHUB_OUTPUT:
#
#   shards=<N>          number of shards; 0 when the diff has no mutants
#   matrix=["1/N",...]  one one-based label per shard for a workflow matrix.
#                       The job name shows the label. The workflow takes the
#                       zero-based index that `cargo mutants --shard k/N`
#                       needs from `strategy.job-index`.
#
# The shard count follows the mutant count, so a large diff does not run into
# the job timeout and a small one does not pay for idle runners. Every shard
# repeats a fixed baseline build and test run, so the count is capped.
#
# <base-ref> is a branch name such as `release/3.x`; the script diffs against
# `origin/<base-ref>`. Diagnostics go to stderr.
#
# --forward-merge marks a forward-merge pull request. Such a pull request only carries code that
# an earlier pull request already ran through this check, so a run would repeat that work at the
# cost of the whole diff (#4073). The plan then has no shards. The weekly sweep still covers the
# scoped set.
#
# Setup errors exit 2. This script has no survivor exit code, so 2 cannot read as a finding here.
# The shard script uses a different code for setup errors (#3814).
set -euo pipefail

usage() {
    sed -n "2,24p" "$0" | sed 's/^# \{0,1\}//' >&2
}

per_shard=6
max_shards=16
base_ref=""
forward_merge=no

while [[ $# -gt 0 ]]; do
    case "$1" in
    -h | --help)
        usage
        exit 0
        ;;
    --per-shard)
        per_shard="${2:?--per-shard needs a number}"
        shift 2
        ;;
    --max-shards)
        max_shards="${2:?--max-shards needs a number}"
        shift 2
        ;;
    --forward-merge)
        forward_merge=yes
        shift
        ;;
    -*)
        echo "mutants-plan: unknown option '$1'" >&2
        usage
        exit 2
        ;;
    *)
        base_ref="$1"
        shift
        ;;
    esac
done

if [[ -z "$base_ref" ]]; then
    echo "mutants-plan: a base ref is required, for example release/3.x" >&2
    usage
    exit 2
fi
# A branch name is attacker-controllable in CI, so check its shape before use.
if ! [[ "$base_ref" =~ ^[A-Za-z0-9._/-]+$ ]]; then
    echo "mutants-plan: base ref '$base_ref' has characters outside [A-Za-z0-9._/-]" >&2
    exit 2
fi
for value in "$per_shard" "$max_shards"; do
    if ! [[ "$value" =~ ^[1-9][0-9]{0,3}$ ]]; then
        echo "mutants-plan: '$value' is not a positive number of at most 4 digits" >&2
        exit 2
    fi
done

if [[ "$forward_merge" == yes ]]; then
    echo "mutants-plan: forward-merge pull request, so its code was checked in the pull requests that it carries. No shards." >&2
    echo "shards=0"
    echo "matrix=[]"
    exit 0
fi

diff_file="$(mktemp)"
list_out="$(mktemp)"
list_err="$(mktemp)"
trap 'rm -f "$diff_file" "$list_out" "$list_err"' EXIT
git diff "origin/${base_ref}...HEAD" >"$diff_file"

count=0
# The file list is read in full before grep looks at it. With `grep -q` on a pipe, grep can exit at
# the first match, git then gets SIGPIPE, and pipefail reads the pipe as a failure, so a large diff
# would count zero mutants and skip the run.
changed_files="$(git diff --name-only "origin/${base_ref}...HEAD")"
if grep -q '\.rs$' <<<"$changed_files"; then
    # cargo-mutants 27 exits 0 for a diff with no mutable code, so a non-zero exit is a real
    # failure. Counting it as zero mutants would skip the mutation run and pass the check (#3569).
    if ! cargo mutants --list --workspace --in-diff "$diff_file" >"$list_out" 2>"$list_err"; then
        echo "mutants-plan: 'cargo mutants --list' failed, so the plan cannot count mutants:" >&2
        cat "$list_err" >&2
        exit 1
    fi
    count="$(grep -c . "$list_out" || true)"
fi

shards=$(((count + per_shard - 1) / per_shard))
if ((shards > max_shards)); then
    shards="$max_shards"
fi

matrix="[]"
if ((shards > 0)); then
    entries=()
    for ((k = 0; k < shards; k++)); do
        entries+=("\"$((k + 1))/${shards}\"")
    done
    matrix="[$(
        IFS=,
        echo "${entries[*]}"
    )]"
fi

echo "mutants-plan: $count mutants, $shards shards" >&2
echo "shards=$shards"
echo "matrix=$matrix"
