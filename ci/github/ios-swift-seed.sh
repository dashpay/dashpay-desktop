# shellcheck shell=bash disable=SC2034,SC2154
# Sourced by ios-release-build.sh (the IPA) and ios-compile-check.sh, with `here` (ci/github), `root` (the checkout) and
# `work` (an existing scratch directory) set: pins what SwiftPM may resolve, and sets an EXIT trap that takes the pins
# out again.

# repository revision (git commit) and version of every remote Swift package the build may resolve.
SWIFT_PINS="https://github.com/brendonovich/swift-rs 207e4bfe5d36fdd0cc08f28d1849ff94ac7e24b8"
SWIFT_RS_URL="https://github.com/Brendonovich/swift-rs"
SWIFT_RS_REV="207e4bfe5d36fdd0cc08f28d1849ff94ac7e24b8"
SWIFT_RS_VERSION="1.0.9"

# Pin swift-rs BEFORE SwiftPM resolves anything (#2283): unpack every iOS dependency crate with `cargo metadata`,
# back up any pre-existing lockfile, and seed a Package.resolved v2 (identity "swift-rs") next to every Swift
# package in the graph (Tauri's mobile/ios-api, the plugins' ios/, and rust/crates/tauri-plugin-dw-device/ios).
# Restore pre-existing lockfiles and remove newly created ones on exit.
seed_journal=$work/seed-journal.jsonl
cleanup_seeded() {
  python3 -I "$here/ios-swift-pins.py" restore --journal "$seed_journal"
}
trap cleanup_seeded EXIT

cargo metadata --manifest-path "$root/rust/crates/dw-app/Cargo.toml" \
  --filter-platform aarch64-apple-ios --locked --format-version 1 \
  > "$work/ios-cargo-metadata.json"
python3 -I "$here/ios-swift-pins.py" seed \
  --metadata "$work/ios-cargo-metadata.json" \
  --journal "$seed_journal" \
  --backup-dir "$work/seed-backups" \
  --url "$SWIFT_RS_URL" \
  --rev "$SWIFT_RS_REV" \
  --version "$SWIFT_RS_VERSION" \
  > "$work/seeded-packages.txt"
seeded=()
while IFS= read -r f; do
  [[ -n "$f" ]] && seeded+=("$f")
done < "$work/seeded-packages.txt"
((${#seeded[@]})) || { echo "::error::ios-swift-seed: seeded 0 Swift Package.resolved files" >&2; exit 1; }
echo "ios-swift-seed: seeded Package.resolved before resolution for ${#seeded[@]} Swift package(s)" >&2
