#!/usr/bin/env bash
# Coordinate local compiler legs with slooper-test-lifecycle.py's harness.
# Do NOT wrap cargo test: its inner runner would wait on this same lock.
set -u

acquire_slot() {
  # Preserve the original command if account/lock facilities are unavailable.
  command -v flock >/dev/null && command -v getent >/dev/null || return 0
  local entry account_home slot_dir wait_s rc
  entry=$(getent passwd "$(id -u)") || return 0
  IFS=: read -r _ _ _ _ _ account_home _ <<< "$entry"
  [[ $account_home == /* ]] || return 0
  slot_dir="$account_home/.cache/slooper-test-slots"
  # Use the passwd home even under sandboxed HOME; ignore legacy
  # SLOOPER_TEST_SLOTS. Never replace the installed runner's slot-0 inode.
  if ! mkdir -p -m 700 -- "$slot_dir" 2>/dev/null || [[ ! -w $slot_dir ]] ||
     ! { exec {slot}>> "$slot_dir/slot-0"; } 2>/dev/null; then
    return 0
  fi

  wait_s=${SLOOPER_TEST_SLOT_WAIT_S-10800}
  # Validate the decimal before using flock's seconds-based timer.
  if ! LC_ALL=C awk -v s="$wait_s" 'BEGIN {
    exit !(s ~ /^\+?([0-9]+(\.[0-9]*)?|\.[0-9]+)([eE][+-]?[0-9]+)?$/ &&
           s+0 > 0 && s+0 < 9223372036854775808)
  }'; then
    echo 'with-test-slot: SLOOPER_TEST_SLOT_WAIT_S must be finite and positive' >&2
    return 75
  fi
  flock -n -E 75 "$slot"
  rc=$?
  if [[ $rc == 75 ]]; then
    echo 'with-test-slot: sole test slot busy; queued' >&2
    LC_ALL=C flock -w "$wait_s" -E 75 "$slot"
    rc=$?
    if [[ $rc == 75 ]]; then
      echo 'with-test-slot: timed out waiting for test slot; command not started' >&2
    fi
  fi
  return "$rc"
}

# Truncate the previous step log even on a queue timeout. Redirect only the
# command, so the queue notice reaches the terminal rather than a log file.
log=
if [[ ${1:-} == --log ]]; then
  log=$2
  shift 2
  : > "$log" || exit $?
fi
acquire_slot || exit $?
if [[ -n $log ]]; then
  exec > "$log" 2>&1
fi
# The compiler inherits the locked descriptor; it is released on exit.
exec "$@"
