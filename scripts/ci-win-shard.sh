#!/usr/bin/env bash
# Run one shard of the lib suite (Windows CI). Shards are round-robin over the
# sorted test list, so every test lands in exactly one shard. Names are passed
# in chunks to stay under the Windows command-line limit, and every chunk gets
# its own ci-suite-guard verdict (v84: the log decides, never cargo's rc).
#
#   usage: ci-win-shard.sh <index 1..count> <count>
set -euo pipefail

idx="${1:?usage: ci-win-shard.sh <index> <count>}"
count="${2:?usage: ci-win-shard.sh <index> <count>}"
max_chars="${SHARD_MAX_ARG_CHARS:-20000}"
dir=target/test-logs
mkdir -p "$dir"
base=("${SHARD_CARGO:-cargo}" test --profile citest --lib --locked --no-fail-fast --)

"${base[@]}" --list --format terse >"$dir/shard-list.txt"
sed -n 's/\r$//; s/: test$//p' "$dir/shard-list.txt" | LC_ALL=C sort >"$dir/shard-names.txt"
total=$(grep -c . "$dir/shard-names.txt" || true)
mapfile -t names < <(awk -v i="$idx" -v n="$count" '(NR-1)%n==i-1' "$dir/shard-names.txt")
if [ "${#names[@]}" -eq 0 ]; then
  echo "SHARD FAILED: no tests assigned to $idx/$count ($total listed)"
  exit 1
fi

chunk=()
len=0
chunks=0
ran=0
rc=0

run_chunk() {
  chunks=$((chunks + 1))
  local log="$dir/ci-win-shard$idx-$chunks.log" passed
  bash scripts/ci-suite-guard.sh "win-suite-$idx-chunk$chunks" "$log" \
    "${base[@]}" --include-ignored --exact "${chunk[@]}" || rc=1
  passed=$(sed 's/\x1b\[[0-9;]*[A-Za-z]//g' "$log" |
    sed -n 's/^test result: .* \([0-9][0-9]*\) passed;.*/\1/p' |
    awk '{s+=$1} END {print s+0}')
  ran=$((ran + passed))
  chunk=()
  len=0
}

for name in "${names[@]}"; do
  if [ "${#chunk[@]}" -gt 0 ] && [ $((len + ${#name} + 1)) -gt "$max_chars" ]; then
    run_chunk
  fi
  chunk+=("$name")
  len=$((len + ${#name} + 1))
done
run_chunk

if [ "$ran" -lt "${#names[@]}" ]; then
  echo "SHARD FAILED: only $ran of ${#names[@]} assigned tests reported passed"
  rc=1
fi
echo "shard $idx/$count: $ran passed, ${#names[@]} assigned of $total listed, $chunks chunk(s)"
exit "$rc"
