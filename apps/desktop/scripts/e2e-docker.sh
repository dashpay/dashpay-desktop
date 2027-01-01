#!/usr/bin/env bash
# Playwright (fixture backend, no engine) in the pinned Playwright image, as CI's
# "UI tests (Playwright, axe)" job runs it: same image, same commands. Arguments go to
# `playwright test`, e.g.
#
#   scripts/e2e-docker.sh                                  # the whole suite
#   DW_VISUAL=1 scripts/e2e-docker.sh --project=chromium e2e/visual.spec.ts
#   DW_VISUAL=1 scripts/e2e-docker.sh --project=chromium --update-snapshots=all e2e/visual.spec.ts
#
# The image has the browsers and their system libraries; pnpm, its store and the container's
# own node_modules (mounted over the checkout's, so a local run leaves the host install alone)
# live in $DW_E2E_CACHE (default .e2e-cache/, ignored by git). Files are written as the calling
# user.
set -euo pipefail
cd "$(dirname "$0")/.."
app=$PWD
repo=$(cd ../.. && pwd)
playwright=$(node -p 'require("./package.json").devDependencies["@playwright/test"]')
pnpm_version=$(node -p 'require("./package.json").packageManager.split("@")[1]')
playwright_digest="sha256:d25b33f3d4d72b7cdc149823ebe8ced8df5d9cd2ceb543cfc92e1bfac071d2e5"
image="mcr.microsoft.com/playwright:v${playwright}-noble@${playwright_digest}"
cache=${DW_E2E_CACHE:-$app/.e2e-cache}
# Docker would create a missing mount point as root, and a later `pnpm install` on the host would fail.
mkdir -p "$cache/node_modules" "$app/node_modules"

# DW_ROUTE_SHOTS=<dir>: e2e/routes.spec.ts also writes each route's screenshot there.
shots=()
if [[ -n "${DW_ROUTE_SHOTS:-}" ]]; then
  mkdir -p "$DW_ROUTE_SHOTS"
  shots=(-e "DW_ROUTE_SHOTS=$DW_ROUTE_SHOTS" -v "$DW_ROUTE_SHOTS:$DW_ROUTE_SHOTS")
fi
# DW_SPACING_SHOTS=<dir>: e2e/dialog-spacing.spec.ts also writes each state's dialog or form there.
if [[ -n "${DW_SPACING_SHOTS:-}" ]]; then
  [[ "$DW_SPACING_SHOTS" == /* ]] || { echo "DW_SPACING_SHOTS must be an absolute path" >&2; exit 2; }
  mkdir -p "$DW_SPACING_SHOTS"
  shots+=(-e "DW_SPACING_SHOTS=$DW_SPACING_SHOTS" -v "$DW_SPACING_SHOTS:$DW_SPACING_SHOTS")
fi
# DW_SWEEP_DIR=<dir>: e2e/layout-sweep.spec.ts writes its shots and metrics there (scripts/layout-sweep.sh).
if [[ -n "${DW_SWEEP_DIR:-}" ]]; then
  [[ "$DW_SWEEP_DIR" == /* ]] || { echo "DW_SWEEP_DIR must be an absolute path" >&2; exit 2; }
  mkdir -p "$DW_SWEEP_DIR"
  shots+=(-e "DW_SWEEP_DIR=$DW_SWEEP_DIR" -v "$DW_SWEEP_DIR:$DW_SWEEP_DIR")
  for var in DW_SWEEP_SIZES DW_SWEEP_SIDEBAR DW_SWEEP_ONLY; do
    [[ -n "${!var:-}" ]] && shots+=(-e "$var=${!var}")
  done
fi

# DW_WORKERS: the phone suite's worker count (playwright.mobile.config.ts), passed on only when set: an
# empty value would read as 0 workers.
[[ -n "${DW_WORKERS:-}" ]] && shots+=(-e "DW_WORKERS=$DW_WORKERS")

docker run --rm --init --ipc=host --ulimit core=0 --user "$(id -u):$(id -g)" \
  -e CI=1 -e HOME=/cache/home -e npm_config_cache=/cache/npm -e DW_VISUAL="${DW_VISUAL:-}" -e DW_README_SHOTS="${DW_README_SHOTS:-}" -e DW_PIN_SHAKE_SHOTS="${DW_PIN_SHAKE_SHOTS:-}" "${shots[@]}" \
  -v "$repo:$repo" -v "$cache/node_modules:$app/node_modules" -v "$cache:/cache" -w "$app" "$image" \
  bash -euo pipefail -c '
    want=$(node -p '\''require("./package.json").devDependencies["@playwright/test"]'\'')
    img=$(node -p '\''JSON.parse(require("fs").readFileSync("/ms-playwright/.docker-info", "utf8")).driverVersion'\'')
    [[ "$img" == "$want" ]] || { echo "e2e-docker: image has Playwright $img, package.json pins $want (update playwright_digest)" >&2; exit 1; }
    npm install --global --prefix /cache/npm-global "pnpm@$0" >/dev/null
    export PATH=/cache/npm-global/bin:$PATH
    pnpm install --frozen-lockfile --store-dir /cache/pnpm-store
    pnpm build:fixture
    pnpm exec playwright test "$@"
  ' "$pnpm_version" "$@"
