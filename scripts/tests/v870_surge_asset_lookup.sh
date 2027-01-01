#!/usr/bin/env bash
# Invoked by the Linux lib pin. Runs the real scripts/ci-surge-asset.sh with
# stand-ins for curl and sleep: no network, no waiting.
set -euo pipefail
repo=$(cd "$(dirname "$0")/../.." && pwd)
scratch=$(mktemp -d)
trap 'rm -rf -- "$scratch"' EXIT
fail() { printf 'pin failed: %s\n' "$*" >&2; cat "$scratch/err" >&2; exit 1; }

base=https://github.com/surge-synthesizer/surge/releases/download/Nightly
want=$base/surge-xt-win64-NIGHTLY-2027-01-01-7671e95-pluginsonly.zip
# Asset order and names as published on 2027-01-01.
listing() {
  echo '{'
  for name in "$@"; do
    printf '      "name": "%s",\n      "browser_download_url": "%s"\n' "$name" "$base/$name"
  done
  echo '}'
}
others=(
  surge-xt-macos-NIGHTLY-2027-01-01-7671e95-pluginsonly.zip
  surge-xt-linux-NIGHTLY-2027-01-01-7671e95-pluginsonly.tar.gz
  surge-xt-win64-juce7-NIGHTLY-2027-01-01-7671e95-pluginsonly.zip
  surge-xt-win64-arm64ec-NIGHTLY-2027-01-01-7671e95-pluginsonly.zip
  surge-xt-win64-arm64-NIGHTLY-2027-01-01-7671e95-pluginsonly.zip
  surge-xt-win64-NIGHTLY-2027-01-01-7671e95-setup.exe
  surge-xt-win64-NIGHTLY-2027-01-01-7671e95-portable-install.zip
)
listing "${others[@]}" > "$scratch/missing"
listing "${others[@]}" "${want##*/}" > "$scratch/present"
listing > "$scratch/empty"
printf '{\n  "message": "API rate limit exceeded"\n}\n' > "$scratch/limited"
printf '      "browser_download_url": "%s' "${want%.zip}" > "$scratch/cut"

# Each line of `plan` is one reply: body file, HTTP status, curl exit code.
# The last line repeats.
mkdir "$scratch/bin"
cat > "$scratch/bin/curl" <<'STUB'
#!/usr/bin/env bash
echo "$*" >> "$SCRATCH/calls"
n=$(wc -l < "$SCRATCH/calls")
total=$(wc -l < "$SCRATCH/plan")
read -r body status rc < <(sed -n "$((n < total ? n : total))p" "$SCRATCH/plan")
cat "$SCRATCH/$body"
printf '\n%s' "$status"
exit "$rc"
STUB
printf '#!/usr/bin/env bash\necho "$1" >> "$SCRATCH/sleeps"\n' > "$scratch/bin/sleep"
chmod +x "$scratch/bin/curl" "$scratch/bin/sleep"

lookup() {
  printf '%s\n' "$@" > "$scratch/plan"
  : > "$scratch/calls"
  : > "$scratch/sleeps"
  rc=0
  # A lookup that never gives up must fail here, not hang the suite.
  SCRATCH=$scratch PATH="$scratch/bin:$PATH" timeout 60 \
    bash "$repo/scripts/ci-surge-asset.sh" > "$scratch/out" 2> "$scratch/err" || rc=$?
  calls=$(wc -l < "$scratch/calls")
  waited=$(awk '{ s += $1 } END { print s + 0 }' "$scratch/sleeps")
}
finds() {
  local after=$1; shift
  lookup "$@"
  [ "$rc" -eq 0 ] || fail "exit $rc for: $*"
  [ "$(cat "$scratch/out")" = "$want" ] || fail "wrong URL '$(cat "$scratch/out")' for: $*"
  [ "$calls" -eq "$after" ] || fail "$calls calls, expected $after, for: $*"
}
gives_up() {
  local reason=$1; shift
  lookup "$@"
  [ "$rc" -eq 1 ] || fail "exit $rc, expected 1, for: $*"
  [ ! -s "$scratch/out" ] || fail "printed '$(cat "$scratch/out")' for: $*"
  [ "$calls" -eq 20 ] || fail "$calls calls, expected 20, for: $*"
  # Longer than the 4.5 minute gap it exists for, well inside the job's limit.
  [ "$waited" -ge 540 ] && [ "$waited" -le 900 ] || fail "waited $waited s for: $*"
  [ "$(grep -c '^::error::' "$scratch/err")" -eq 1 ] || fail "no single ::error:: for: $*"
  grep '^::error::' "$scratch/err" | grep -qF -- "$reason" || fail "error does not say '$reason'"
}

finds 1 'present 200 0'
[ "$waited" -eq 0 ] || fail "waited $waited s with the asset listed"
grep -q -- '--max-time' "$scratch/calls" || fail "a stalled request is not bounded"
finds 2 'missing 200 0' 'present 200 0'
finds 5 'empty 200 0' 'limited 403 0' 'cut 200 18' 'missing 200 0' 'present 200 0'
gives_up 'HTTP 200, win64 assets or API message: surge-xt-win64-juce7-NIGHTLY' 'missing 200 0'
gives_up 'HTTP 200, win64 assets or API message: none' 'empty 200 0'
gives_up 'HTTP 403, win64 assets or API message: API rate limit exceeded' 'limited 403 0'
gives_up 'curl exit 18' 'cut 200 18'
echo "surge asset lookup: found late, never substituted, gave up after 20 calls"
