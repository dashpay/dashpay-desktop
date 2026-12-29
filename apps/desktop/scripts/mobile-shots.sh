#!/usr/bin/env bash
# The phone layout's core screens as PNGs, light and dark, from the fixture build:
#   scripts/mobile-shots.sh [out-dir] [project]
# out-dir defaults to /work/scratch/dw-mobile/shots/ours-web; project to iphone-webkit (390×844);
# android-chromium shoots 360×740. Serves dist-fixture on DW_E2E_PORT (default 14763): build it
# first with `pnpm build:fixture`.
set -euo pipefail
cd "$(dirname "$0")/.."
out="${1:-/work/scratch/dw-mobile/shots/ours-web}"
project="${2:-iphone-webkit}"
export DW_E2E_PORT="${DW_E2E_PORT:-14763}"
rm -rf "$out/light" "$out/dark"
DW_MOBILE_SHOTS="$out" DW_SHOT_PROJECT="$project" pnpm exec playwright test -c playwright.mobile.config.ts shots.spec.ts --project "$project" --workers "${DW_WORKERS:-4}"
echo "shots: $out/{light,dark}"
