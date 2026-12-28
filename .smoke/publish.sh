#!/bin/bash
# Pushes shots/ (pictures shrunk to JPEG) to the ci/mac-smoke-results branch under $1/.
set -euo pipefail
name="$1"; shots="$2"
work="$(mktemp -d)"
git init -q "$work" && cd "$work"
git remote add origin "https://x-access-token:${GH_TOKEN}@github.com/${GITHUB_REPOSITORY}"
for attempt in 1 2 3 4 5; do
  if git fetch -q --depth 1 origin ci/mac-smoke-results; then git checkout -qf -B r FETCH_HEAD; else git checkout -q --orphan r; fi
  rm -rf "$name" && mkdir -p "$name"
  for p in "$shots"/*.png; do [[ -e "$p" ]] && sips -Z 1600 -s format jpeg -s formatOptions 70 "$p" --out "$name/$(basename "${p%.png}").jpg" >/dev/null; done
  cp "$shots"/*.json "$shots"/*.log "$shots"/*.txt "$name"/ 2>/dev/null || true
  git add -A && git -c user.name=smoke -c user.email=smoke@users.noreply.github.com commit -qm "$name from run $GITHUB_RUN_ID"
  git push -q origin r:ci/mac-smoke-results && exit 0
  sleep $((attempt * 7))
done
exit 1
