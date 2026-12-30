#!/usr/bin/env bash
# release.yml: `pnpm tauri build "$@"`, optionally embedding the updater endpoints of a stable release or a candidate.
# A leading `bundle` runs `pnpm tauri bundle "$@"` instead, with the same config merges: it packages binaries an
# earlier `tauri build --no-bundle` compiled (the macOS universal app, release.yml macos-build and macos).
#
# No key the stable track trusts lives in CI (docs/release/STABLE-UPDATES.md):
#   - DW_ENABLE_UPDATER=1 (set on stable vX.Y.Z tags): merges tauri.updater.conf.json (the stable manifest URL) with
#     createUpdaterArtifacts=false. The stable track is signed with the owner's offline OpenPGP key, pinned in the
#     app at build time, and has no minisign key: a non-empty plugins.updater.pubkey in tauri.conf.json, a sibling
#     tauri.*.conf.json, a --config argument or TAURI_CONFIG is refused.
#   - DW_RC_UPDATER=1 (set on release candidates that get the candidate feed, decide's rc_feed): merges
#     tauri.candidate.conf.json (the candidate feed and the stable manifest URLs, so a candidate is offered the
#     stable release too; the app pins the candidate public key, dashpay-desktop-rc-updater.pub) with
#     createUpdaterArtifacts=false.
#     The build holds no key: the dashpay-desktop-rc-feed job signs its bundles (docs/release/updater.md).
#   - TAURI_SIGNING_PRIVATE_KEY set: refused. No build of this app makes minisign updater artifacts.
#   - Otherwise (main, dry runs, dispatches, candidates without the feed): plain build without an updater endpoint.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
command=build
if [[ "${1:-}" == bundle ]]; then
  command=bundle
  shift
fi
metainfo_dir=
cleanup() { [[ -z "$metainfo_dir" ]] || rm -rf "$metainfo_dir"; }
trap cleanup EXIT
if [[ -n "${DW_BUILD_VERSION:-}" ]]; then
  case $(uname -s) in
    Linux)
      rpm_config=$("$here/linux-package-version.sh" rpm-config "$DW_BUILD_VERSION")
      [[ -z "$rpm_config" ]] || set -- "$@" --config "$rpm_config"
      metainfo_src="$here/../../rust/crates/dw-app/linux/deb/org.dash.wallet.desktop.metainfo.xml"
      metainfo_dir=$(mktemp -d)
      metainfo_out="$metainfo_dir/org.dash.wallet.desktop.metainfo.xml"
      "$here/flatpak-metainfo.sh" "$metainfo_src" "$DW_BUILD_VERSION" \
        "$(git -C "$here" log -1 --format=%cs)" > "$metainfo_out"
      metainfo_config=$(python3 -I -c '
import json, sys
key = "/usr/share/metainfo/org.dash.wallet.desktop.metainfo.xml"
path = sys.argv[1]
print(json.dumps({"bundle": {"linux": {"deb": {"files": {key: path}}, "rpm": {"files": {key: path}}}}}))
' "$metainfo_out")
      set -- "$@" --config "$metainfo_config"
      ;;
    MINGW* | MSYS* | CYGWIN*)
      # The NSIS installer writes the bundle version to Apps & features and semver-compares it with the
      # installed copy's, so a candidate carries its full version: 1.0.0-rc.9 upgrades 1.0.0-rc.8, and
      # 1.0.0 upgrades both. The exe's numeric file version stays X.Y.Z.0.
      if [[ "$DW_BUILD_VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+-rc\.[0-9]+$ ]]; then
        set -- "$@" --config "{\"version\":\"$DW_BUILD_VERSION\"}"
      fi
      ;;
  esac
fi

if [[ -n "${TAURI_SIGNING_PRIVATE_KEY:-}" ]]; then
  echo "::error::tauri-build: TAURI_SIGNING_PRIVATE_KEY is set: no build makes minisign updater artifacts; unset it (docs/release/STABLE-UPDATES.md)" >&2
  exit 1
fi

if [[ "${DW_RC_UPDATER:-}" == 1 ]]; then
  [[ "${DW_ENABLE_UPDATER:-}" != 1 ]] || { echo "::error::tauri-build: DW_RC_UPDATER=1 and DW_ENABLE_UPDATER=1: a build is a candidate or a stable release, not both" >&2; exit 1; }
  tauri_conf=${TAURI_CONF:-../../rust/crates/dw-app/tauri.conf.json}
  python3 "$here/verify-minisign.py" --check-key-only \
    --pubkey "$(cat "$(dirname "$tauri_conf")/dashpay-desktop-rc-updater.pub")" --distinct-from-tauri "$tauri_conf"
  echo "tauri-build: DW_RC_UPDATER=1: embedding the candidate feed (unsigned; CI signs it) and the stable update manifest URL"
  pnpm tauri "$command" "$@" \
    --config ../../rust/crates/dw-app/tauri.candidate.conf.json \
    --config '{"bundle":{"createUpdaterArtifacts":false}}'
elif [[ "${DW_ENABLE_UPDATER:-}" == 1 ]]; then
  tauri_conf=${TAURI_CONF:-../../rust/crates/dw-app/tauri.conf.json}
  python3 -I - "$tauri_conf" "$@" <<'PY'
import json, os, sys
from pathlib import Path

conf = Path(sys.argv[1])
sources = [(str(conf), conf)] + [(str(p), p) for p in sorted(conf.parent.glob("tauri.*.conf.json"))]
prev = None
extra = [os.environ["TAURI_CONFIG"]] if os.environ.get("TAURI_CONFIG") else []
for a in sys.argv[2:]:
    if prev in ("-c", "--config"):
        extra.append(a)
    elif a.startswith("--config="):
        extra.append(a[len("--config="):])
    prev = a
for value in extra:
    sources.append(("inline --config JSON", value) if value.lstrip().startswith("{") else (value, Path(value)))
for label, src in sources:
    try:
        data = json.loads(src.read_text() if isinstance(src, Path) else src)
    except (OSError, ValueError) as e:
        sys.exit(f"::error::tauri-build: cannot read {label} to check plugins.updater.pubkey: {e}")
    updater = data.get("plugins", {}).get("updater", {}) if isinstance(data, dict) else {}
    if isinstance(updater, dict) and updater.get("pubkey", "") != "":
        sys.exit(f"::error::tauri-build: refusing plugins.updater.pubkey in {label}: the stable track trusts only "
                 "the pinned OpenPGP key, and the app reads no feed while a minisign key is set (docs/release/STABLE-UPDATES.md)")
PY
  echo "tauri-build: DW_ENABLE_UPDATER=1: embedding the stable update manifest URL (signed offline by the owner)"
  pnpm tauri "$command" "$@" \
    --config ../../rust/crates/dw-app/tauri.updater.conf.json \
    --config '{"bundle":{"createUpdaterArtifacts":false}}'
else
  echo "tauri-build: plain build without updater endpoint"
  pnpm tauri "$command" "$@"
fi
