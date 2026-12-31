#!/usr/bin/env bash
# Invoked by the Linux lib pin; never lock the real account's harness slot.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
export SLOT_TEST_HOME="$scratch/account"
export HOME="$scratch/sandboxed-home" # This is not the passwd home.
export SLOOPER_TEST_SLOTS=4 SLOOPER_TEST_SLOT_WAIT_S=5
mkdir -p "$scratch/bin" "$HOME/.cache/slooper-test-slots" "$SLOT_TEST_HOME" "$scratch/copy/scripts"
export PATH="$scratch/bin:$PATH"
cd "$scratch/copy"
cp "$repo"/scripts/{test-quick.sh,test-full.sh,ci-suite-guard.sh,skip-guard.py,quick-skip.txt} scripts/
if [[ -f "$repo/scripts/with-test-slot.sh" ]]; then
  cp "$repo/scripts/with-test-slot.sh" scripts/
fi
cp "$repo"/{Cargo.toml,CHANGELOG.md} .
printf '%s\n' '#!/bin/bash' 'printf "fixture:x:1:1::%s:/bin/bash\n" "$SLOT_TEST_HOME"' > "$scratch/bin/getent"
printf '%s\n' '#!/bin/bash' \
  'case "$1" in' \
  '  test) if ! flock -n "$SLOT_TEST_HOME/.cache/slooper-test-slots/slot-0" true; then echo "test was locked" >&2; exit 1; fi' \
  '        printf "\nsuccesses:\n\n---- fixture stdout ----\n%s\n\n\nsuccesses:\n    fixture\n\n" "${SLOT_TEST_OUTPUT:-}"' \
  '        echo "test result: ok. 1 passed; 0 failed" ;;' \
  '  clippy|check) if flock -n "$SLOT_TEST_HOME/.cache/slooper-test-slots/slot-0" true; then echo "error: compiler ran without the account slot: $*"; exit 1; fi' \
  '                echo "$*" >> "$SLOT_TEST_CALLS"; if [[ ${SLOT_TEST_WARN:-0} = 1 ]]; then echo "warning: fixture lint" >&2; fi' \
  '                exit "${SLOT_TEST_COMPILER_RC:-0}" ;;' \
  '  *) exit 99 ;;' \
  'esac' > "$scratch/bin/cargo"
chmod +x "$scratch/bin/"{getent,cargo}
unset SLOOPER_SKIP_WIN SLOOPER_SKIP_CLIPPY SLOT_TEST_COMPILER_RC SLOT_TEST_WARN
export SLOOPER_E2E=0 SLOT_TEST_CALLS="$scratch/calls"
slot_dir="$SLOT_TEST_HOME/.cache/slooper-test-slots"
mkdir -p "$slot_dir"

check() { if ! "$@"; then printf 'pin failed: %s\n' "$*" >&2; exit 1; fi; }
# Both entry points must lock only their compiler legs, with no new checks.
if ! bash scripts/test-quick.sh > "$scratch/quick.log" 2>&1; then
  cat "$scratch/quick.log" >&2
  exit 1
fi
check grep -q '^QUICK GREEN' "$scratch/quick.log"
check grep -q '^SUMMARY-GUARD ok (quick-lib)' "$scratch/quick.log"
if ! bash scripts/test-full.sh > "$scratch/full.log" 2>&1; then
  cat "$scratch/full.log" >&2
  exit 1
fi
check grep -q '^FULL GREEN' "$scratch/full.log"
check diff -u <(printf '%s\n' \
  'clippy --target x86_64-pc-windows-gnullvm --all-targets --locked' \
  'clippy --all-targets --locked' 'clippy --all-targets --locked' \
  'check --target x86_64-pc-windows-gnullvm --all-targets --locked') "$SLOT_TEST_CALLS"

# v2860: full goes red when a passing test skipped a file this host has, and
# stays green when the file really is missing.
if SLOT_TEST_OUTPUT='skip: /bin/bash is not installed' bash scripts/test-full.sh > "$scratch/full.log" 2>&1; then
  echo 'full accepted a skip for an installed file' >&2
  exit 1
fi
check grep -q '/bin/bash is installed' "$scratch/full.log"
check grep -q '^FULL RED' "$scratch/full.log"
check env SLOT_TEST_OUTPUT='skip: /no/such.vst3 is not installed' bash scripts/test-full.sh > "$scratch/full.log" 2>&1
check grep -q '^FULL GREEN' "$scratch/full.log"

# Quick must go red on silent nonzero status or a warning, in either leg.
for skip in WIN CLIPPY; do
  for defect in SLOT_TEST_COMPILER_RC=75 SLOT_TEST_WARN=1; do
    if env "SLOOPER_SKIP_${skip}=1" "$defect" bash scripts/test-quick.sh > "$scratch/quick.log" 2>&1; then
      echo "quick accepted $defect with SLOOPER_SKIP_${skip}=1" >&2
      exit 1
    fi
    check grep -q '^QUICK RED' "$scratch/quick.log"
  done
done

# Real kernel lock, external to the wrapper. Close fd 9 in the contender so
# it cannot keep the holder's lock alive; keep the log for release ordering.
exec 9>> "$slot_dir/slot-0"
flock -n 9
bash scripts/with-test-slot.sh --log "$scratch/compiler.log" /bin/bash -c 'echo "compiler starts after release"' > "$scratch/queue" 2>&1 9>&- &
contender=$!
# Wait at most 2s for the queue notice; the wrapper itself is also bounded.
for ((i=0; i<100; i++)); do
  if grep -q 'sole test slot busy; queued' "$scratch/queue"; then break; fi
  sleep .02
done
check grep -q 'sole test slot busy; queued' "$scratch/queue"
check test ! -s "$scratch/compiler.log"
rc=0
SLOOPER_TEST_SLOT_WAIT_S=.1 bash scripts/with-test-slot.sh touch "$scratch/unexpected" > "$scratch/timeout" 2>&1 9>&- || rc=$?
check test "$rc" = 75
check test ! -e "$scratch/unexpected"
check grep -q 'timed out' "$scratch/timeout"
cat "$scratch/queue" "$scratch/timeout"
echo 'external holder releases slot-0'
exec 9>&-
check wait "$contender"
check grep 'compiler starts after release' "$scratch/compiler.log"

# Permission bits alone don't force failure when running pins as root. Use
# a read-only kernel filesystem as the fixture's passwd home on all Linux.
rc=0
SLOT_TEST_HOME=/proc/self bash scripts/with-test-slot.sh /bin/bash -c 'echo "bypass ran command"; exit 42' > "$scratch/bypass" 2>&1 || rc=$?
check test "$rc" = 42
check grep -x 'bypass ran command' "$scratch/bypass"
