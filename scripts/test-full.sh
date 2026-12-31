#!/usr/bin/env bash
# Tier-2 FULL gate — run before a release tag (release docs §1) and whenever
# you want belt-and-braces. CI runs this same coverage on every push/PR, so
# the local quick gate (scripts/test-quick.sh) is the day-to-day loop.
#
# Steps (every step RUNS even after a failure; nonzero exit if any failed):
#  1. lib suite, fast tier      (same set as the quick gate — catches edits
#                                that broke the slow set's shared fixtures)
#  2. lib suite, SLOW tier      (only the #[ignore = "slow-tier: …"] pins,
#                                in ITS OWN process — this isolation is the
#                                old 3-chunk dlopen-deadlock protocol, now
#                                a mechanism instead of a filter string)
#  3. e2e                       (live JACK/PipeWire in real time; the tests
#                                self-skip when no server is up)
#  3b. e2e SLOW tier            (the #[ignore = "slow-tier: …"] pins of
#                                tests/e2e.rs — today e2e_v186_rt_fanout_live_mix
#                                — which step 3 and the --lib-scoped step 2
#                                both skip; own process, E2E_LOCK serialized;
#                                self-skips like step 3 when no server is up)
#  3c. skip-guard               (a skipped test counts as ok, so read what
#                                steps 1-3b printed: red when a test skipped a
#                                plugin that is installed here, or gave a
#                                reason it does not know; scripts/skip-guard.py)
#  4. doctests
#  5. clippy zero (native, --all-targets)
#  6. gnullvm cross: cargo check --all-targets (Windows parity gate)
#  7. version drift report      (informational — never fails the gate: Cargo.toml
#                                version vs the newest local v* tag vs the
#                                CHANGELOG top section; the lock half of the
#                                promise is the --locked flag the cargo steps
#                                above already carry)
#
# Read the VERDICT from the `test result:` lines in the summary table below
# — the tail of a plugin-heavy log is sfizz leak-detector shutdown noise.
#
# Knobs: SLOOPER_TEST_PROFILE=citest (default)  SLOOPER_E2E=0 to skip steps 3 + 3b
set -uo pipefail
cd "$(dirname "$0")/.."
PROFILE="${SLOOPER_TEST_PROFILE:-citest}"
LOGDIR="target/test-logs"
mkdir -p "$LOGDIR"
declare -a NAMES STEPS RCS LOGS
t0=$(date +%s)

run_step() { # name timeout cmd... (output -> $LOGDIR/<name>.log)
  local name=$1 tmo=$2; shift 2
  echo "== $name =="
  case "$1 $2" in
    'cargo clippy'|'cargo check')
      # Runtime timeout starts after admission; queue notices go to stderr.
      scripts/with-test-slot.sh --log "$LOGDIR/$name.log" timeout "$tmo" "$@" ;;
    *) # Cargo test already takes the slot inside its harness runner.
      timeout "$tmo" "$@" > "$LOGDIR/$name.log" 2>&1 ;;
  esac
  local rc=$?
  local res; res=$(grep -E "^test result:" "$LOGDIR/$name.log" | tail -1)
  echo "   rc=$rc ${res:+| }$res"
  NAMES+=("$name"); STEPS+=("$*"); RCS+=("$rc"); LOGS+=("$LOGDIR/$name.log")
  [ $rc -eq 0 ] || return 1
  # cargo's rc lies when the sfizz exit-hush trap is armed (v35), so for cargo
  # TEST steps the LOG is the verdict — judged by the ONE shared implementation
  # CI uses (ci-suite-guard.sh --verify-log: every `test result:` line 0 failed,
  # no `... FAILED` line, >=1 summary line).
  case "$*" in
    *cargo*test*) bash scripts/ci-suite-guard.sh --verify-log "$name" "$LOGDIR/$name.log" | sed 's/^/   /' | head -40
                  [ "${PIPESTATUS[0]}" -eq 0 ] || return 1 ;;
  esac
}

fail=0
# --show-output: the skip guard below reads what passing tests printed.
run_step lib-fast 900 cargo test --profile "$PROFILE" --lib --locked -- --show-output || fail=1
run_step lib-slow 900 cargo test --profile "$PROFILE" --lib --locked -- --ignored --show-output || fail=1
if [ "${SLOOPER_E2E:-1}" = 1 ]; then
  run_step e2e 900 cargo test --profile "$PROFILE" --test e2e --locked -- --show-output || fail=1
  # Step 3b — e2e slow tier. `--ignored` (no name filter) runs EVERY
  # `#[ignore = "slow-tier: …"]` pin in tests/e2e.rs, so a future slow e2e pin
  # is covered the moment it lands. Without a live JACK/PipeWire server each
  # pin returns early ("skipping: …") and the step is green; the verdict line
  # below says which happened (--show-output keeps the `test <name> ... ok` line whole AND prints the skip line). CI DISPOSITION (decided, not an oversight):
  # NOT mirrored in .github/workflows/ci.yml — hosted runners carry no audio
  # server and these pins assert real-time routing TIMING (multi-second ramp /
  # restore windows) that a dummy-driver JACK on a shared VM cannot make
  # deterministic, so the quick gate stays hermetic and THIS local step is the
  # authoritative runner (release gate, run on the live-JACK desktop).
  run_step e2e-slow 900 cargo test --profile "$PROFILE" --test e2e --locked -- --ignored --show-output || fail=1
  if grep -qE '^test result: ok\. [1-9][0-9]* passed' "$LOGDIR/e2e-slow.log"; then
    if grep -q '^skipping: ' "$LOGDIR/e2e-slow.log"; then
      echo "   e2e-slow: no audio server — slow-tier e2e pins SKIPPED (not exercised on this host)"
    else
      echo "   e2e-slow: slow-tier e2e pins RAN against the live server"
    fi
  else
    # --ignored matched nothing ok: the pin was renamed/un-ignored away or the
    # run died — never let the step pass vacuously.
    echo "   e2e-slow: NO slow-tier e2e pin reported ok — failing (vacuous run)"
    fail=1
  fi
fi
run_step skip-guard 60 python3 scripts/skip-guard.py "${LOGS[@]}" || fail=1
sed 's/^/   /' "$LOGDIR/skip-guard.log"
run_step doctests 600 cargo test --profile "$PROFILE" --doc --locked || fail=1
run_step clippy-native 900 cargo clippy --all-targets --locked || fail=1
if grep -qE '^warning: |^error' "$LOGDIR/clippy-native.log"; then
  echo "   clippy NOT zero (rc was 0 but warnings present) — failing"
  NAMES+=(clippy-zero); STEPS+=("grep clippy-zero"); RCS+=(1); LOGS+=("$LOGDIR/clippy-native.log")
  fail=1
else
  NAMES+=(clippy-zero); STEPS+=("grep clippy-zero"); RCS+=(0); LOGS+=("$LOGDIR/clippy-native.log")
fi
run_step gnullvm-check 900 cargo check --target x86_64-pc-windows-gnullvm --all-targets --locked || fail=1

# Step 7 — version drift report (informational; never touches $fail, never in
# the verdict table). REL-3 (release-build.md §1.5) is what puts these three in
# sync AT a tag: Cargo.toml version == tag (minus v) == CHANGELOG top section.
# Between releases the normal state is Cargo.toml == newest tag with
# [Unreleased] on top. Local git only — no network, no gh.
echo
echo "== version-drift (informational) =="
ver=$(grep -m1 '^version' Cargo.toml | cut -d'"' -f2)
tag=$(git tag -l 'v[0-9]*' 2>/dev/null | grep -xE 'v[0-9]+(\.[0-9]+){2}' | sort -V | tail -1)
top=$(grep -m1 '^## \[' CHANGELOG.md | sed -E 's/^## \[([^]]*)\].*/\1/')
echo "   Cargo.toml=$ver  CHANGELOG-top=${top:-<none>}  newest-tag=${tag:-<none>}"
pending=$(find changelog.d -name '*.md' ! -name README.md 2>/dev/null | wc -l)
if [ "$pending" -gt 0 ]; then
  echo "   $pending changelog.d fragment(s) not folded yet: changelog.d/README.md, Release prep"
fi
if [ -z "$tag" ]; then
  echo "   no local v* tags — tag leg skipped (a shallow clone has none)"
elif [ "$top" != "Unreleased" ] && [ "$top" != "$ver" ]; then
  echo "   DRIFT: CHANGELOG top (${top:-<missing>}) disagrees with Cargo.toml ($ver)"
elif [ "$ver" = "${tag#v}" ]; then
  echo "   at the last-release state ($ver == ${tag#v}); a new tag needs the"
  echo "   REL-3 bump + CHANGELOG finalization first (release-build.md §1.5)"
elif [ "$top" = "Unreleased" ]; then
  echo "   DRIFT: Cargo.toml bumped to $ver but CHANGELOG top is still"
  echo "   [Unreleased] — REL-3 finalization pending; a tag now ships it raw"
else
  echo "   REL-3 window: Cargo.toml ($ver) and CHANGELOG top agree; the"
  echo "   v$ver tag is not on this tree yet (newest local: $tag)"
fi

echo
echo "================= FULL SUITE SUMMARY ($(( $(date +%s) - t0 ))s) ================="
for i in "${!NAMES[@]}"; do
  printf "  %-16s rc=%-3s  %s\n" "${NAMES[$i]}" "${RCS[$i]}" "$(grep -E '^test result:' "${LOGS[$i]}" | tail -1 | cut -c1-72)"
done
if [ $fail -eq 0 ]; then
  echo "FULL GREEN — ok to proceed with the release dance (see release-build.md)."
else
  echo "FULL RED — see $LOGDIR/<step>.log; failing test names above."
fi
exit $fail
