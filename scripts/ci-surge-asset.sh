#!/usr/bin/env bash
# Print the download URL of Surge's win64 plugins-only nightly, for the
# blocking CLAP editor step in ci.yml.
#
# Surge replaces its nightly by deleting every asset on the mutable "Nightly"
# tag and uploading the new ones one at a time. This zip is among the last, so
# it was missing for about 4.5 minutes on 2027-01-01. Look again every 30 s for
# 9.5 minutes, then fail. Only the URL goes to stdout.
set -uo pipefail

api="https://api.github.com/repos/surge-synthesizer/surge/releases/tags/Nightly"
attempts=20
pause=30

for ((i = 1; i <= attempts; i++)); do
  rc=0
  reply=$(curl -sSL --max-time 30 -w '\n%{http_code}' "$api") || rc=$?
  status=${reply##*$'\n'}
  url=
  # A failed transfer can end in the middle of a URL.
  if [ "$rc" -eq 0 ]; then
    # The x64 build has no juce7 or arm marker between "win64" and "NIGHTLY".
    url=$(grep browser_download_url <<< "$reply" | grep "win64-NIGHTLY" | grep pluginsonly | head -1 | cut -d '"' -f 4)
  fi
  if [ -n "$url" ]; then
    printf '%s\n' "$url"
    exit 0
  fi
  seen=$(grep -oE '"(name": "[^"]*win64|message": ")[^"]*' <<< "$reply" | cut -d '"' -f 4 | tr '\n' ' ')
  why="curl exit $rc, HTTP ${status:-none}, win64 assets or API message: ${seen:-none}"
  echo "Surge win64 pluginsonly zip not listed (attempt $i/$attempts; $why)" >&2
  if [ "$i" -lt "$attempts" ]; then sleep "$pause"; fi
done
echo "::error::no Surge win64 pluginsonly zip after $attempts attempts, $pause s apart; last reply: $why" >&2
exit 1
