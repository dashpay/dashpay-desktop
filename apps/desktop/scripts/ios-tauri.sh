#!/usr/bin/env bash
# Runs the Tauri CLI against rust/crates/dw-app (as scripts/tauri.mjs does) with
# a node that starts and rustup's cargo first in PATH (docs/mobile.md, iOS). ios-build.sh and the Xcode
# project's "Build Rust Code" phase (rust/crates/dw-app/gen/apple/project.yml)
# both call it, so no node path is fixed at `tauri ios init` time.
#
#   scripts/ios-tauri.sh <tauri args>   e.g. ios build, ios xcode-script …
#   scripts/ios-tauri.sh --which-node   prints the node it would use
#
# Xcode starts build phases with a short PATH, and a Homebrew rustc there
# ignores rust/rust-toolchain.toml. node is the first that starts of
# $NODE_BINARY, the PATH, and the usual install locations.
set -euo pipefail

desktop=$(cd "$(dirname "$0")/.." && pwd)
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH:/opt/homebrew/bin:/usr/local/bin"

candidates=()
[ -n "${NODE_BINARY:-}" ] && candidates+=("$NODE_BINARY")
command -v node >/dev/null 2>&1 && candidates+=("$(command -v node)")
candidates+=("$HOME/.volta/bin/node" "$HOME/.local/share/mise/shims/node" "$HOME/.asdf/shims/node")
for dir in "$HOME"/.nvm/versions/node/*/bin; do candidates+=("$dir/node"); done

node=
for c in "${candidates[@]}"; do
  if [ -x "$c" ] && "$c" -e 0 >/dev/null 2>&1; then node=$c; break; fi
done
[ -n "$node" ] || { echo "error: no working node; set NODE_BINARY (tried: ${candidates[*]})" >&2; exit 1; }

if [ "${1:-}" = --which-node ]; then echo "$node"; exit 0; fi
cli="$desktop/node_modules/@tauri-apps/cli/tauri.js"
[ -f "$cli" ] || { echo "error: the Tauri CLI is missing; run pnpm install in $desktop" >&2; exit 1; }
# Unlike tauri.mjs this keeps the working directory: the Xcode phase runs in
# gen/apple, where cargo finds rust/rust-toolchain.toml.
export TAURI_APP_PATH="$desktop/../../rust/crates/dw-app" TAURI_FRONTEND_PATH="$desktop"
# The iOS library is a staticlib only for this build (scripts/mobile-cargo/cargo).
export PATH="$desktop/scripts/mobile-cargo:$PATH"

# Xcode on its own (Product > Build, or xcodebuild): the CLI's xcode-script takes its options from
# a `tauri ios build` or `tauri ios dev` that is running, and fails without one. This does its
# work instead: the renderer, then each architecture's library where the phase's output says,
# with the renderer built in (as `tauri ios build` does, in debug too).
project=${SRCROOT:-$PWD}
if [ "${1:-}" = ios ] && [ "${2:-}" = xcode-script ] && [ ! -f "$project/.tauri/cli-options-server.json" ]; then
  shift 2
  # Xcode runs build phases with macOS's /bin/bash 3.2: no empty array may be expanded under set -u.
  platform='' configuration='' archs=''
  while [ $# -gt 0 ]; do
    case "$1" in
      --platform) platform=$2; shift 2 ;;
      --configuration) configuration=$2; shift 2 ;;
      --sdk-root | --framework-search-paths | --header-search-paths | --gcc-preprocessor-definitions) shift 2 ;;
      arm64 | x86_64) archs="$archs $1"; shift ;;
      *) shift ;;
    esac
  done
  [ -n "$archs" ] || { echo "error: no architecture to build (ARCHS)" >&2; exit 1; }
  app=$(cd "$desktop/../../rust/crates/dw-app" && pwd)
  echo "note: no Tauri CLI is running: building the renderer and libapp.a here (scripts/ios-tauri.sh)"
  # pnpm beside node, after rustup's cargo: a Homebrew cargo has no iOS standard library.
  node_dir=$(dirname "$node")
  export PATH="$PATH:$node_dir"
  before=$("$node" -e 'console.log(require(process.argv[1]).build.beforeBuildCommand ?? "")' "$app/tauri.conf.json")
  [ -z "$before" ] || (cd "$desktop" && bash -c "$before")
  # The plugins' build scripts read their configuration as the CLI passes it: the iOS file merged
  # over the main one.
  plugin_config=$("$node" -e '
    const [main, ios] = process.argv.slice(1).map((f) => { try { return require(f); } catch { return {}; } });
    const merge = (a, b) => (b && typeof b === "object" && !Array.isArray(b) && a && typeof a === "object" && !Array.isArray(a)
      ? Object.fromEntries([...new Set([...Object.keys(a), ...Object.keys(b)])].map((k) => [k, k in b ? merge(a[k], b[k]) : a[k]]))
      : b === undefined ? a : b);
    const plugins = merge(main.plugins ?? {}, ios.plugins ?? {});
    for (const [name, config] of Object.entries(plugins))
      console.log(`TAURI_${name.toUpperCase().replaceAll("-", "_")}_PLUGIN_CONFIG=${JSON.stringify(config)}`);
  ' "$app/tauri.conf.json" "$app/tauri.ios.conf.json")
  while IFS= read -r line; do [ -z "$line" ] || export "${line?}"; done <<<"$plugin_config"
  profile=debug release=''
  if [ "$configuration" = release ]; then profile=release release=--release; fi
  target_dir=$(cargo metadata --format-version 1 --no-deps --manifest-path "$app/Cargo.toml" | "$node" -e 'let s = ""; process.stdin.on("data", (d) => (s += d)).on("end", () => console.log(JSON.parse(s).target_directory))')
  for arch in $archs; do
    case "$platform:$arch" in
      "iOS Simulator:arm64") triple=aarch64-apple-ios-sim ;;
      "iOS:arm64") triple=aarch64-apple-ios ;;
      *) echo "error: no iOS library for $platform $arch (an Intel Mac's simulator is not supported)" >&2; exit 1 ;;
    esac
    cargo rustc --package dw-app --manifest-path "$app/Cargo.toml" --target "$triple" --features tauri/custom-protocol --lib ${release:+"$release"} --crate-type staticlib
    mkdir -p "$project/Externals/$arch/$configuration"
    cp "$target_dir/$triple/$profile/libdw_app.a" "$project/Externals/$arch/$configuration/libapp.a"
  done
  exit 0
fi
exec "$node" "$cli" "$@"
