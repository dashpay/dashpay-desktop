#!/usr/bin/env bash
# Regenerates the test fixtures with GnuPG: throwaway keys, manifests and their detached signatures, as
# scripts/sign-stable-release.sh makes them. The tests check at a fixed time (2026-12-05T18:00:00Z).
#
#   rust/crates/dw-update-manifest/testdata/gen.sh
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
export GNUPGHOME=$(mktemp -d)
trap 'gpgconf --kill all; rm -rf "$GNUPGHOME"' EXIT
rm -rf keys manifests
mkdir -p keys manifests
g() { gpg --batch --yes --quiet --pinentry-mode loopback --passphrase '' "$@"; }
fpr_of() { gpg --with-colons --list-keys "$1" | awk -F: '$1 == "fpr" { print $10; exit }'; }
sub_of() { gpg --with-colons --list-keys "$1" | awk -F: '$1 == "sub" { s = 1; next } s && $1 == "fpr" { print $10; exit }'; }

# owner: a certify-only Ed25519 primary key with an Ed25519 signing subkey (the usual offline/smartcard layout).
g --quick-gen-key 'Test Owner <owner@test.invalid>' ed25519 cert never
owner=$(fpr_of owner@test.invalid)
g --quick-add-key "$owner" ed25519 sign never
# rsa: an RSA-3072 primary key that signs itself (GnuPG's older default).
g --quick-gen-key 'Test RSA <rsa@test.invalid>' rsa3072 sign,cert never
rsa=$(fpr_of rsa@test.invalid)
# both: a primary key that may sign and a signing subkey (the release key's layout): only the subkey counts.
g --quick-gen-key 'Test Both <both@test.invalid>' ed25519 sign,cert never
both=$(fpr_of both@test.invalid)
g --quick-add-key "$both" ed25519 sign never
# other: any other key.
g --quick-gen-key 'Test Other <other@test.invalid>' ed25519 sign,cert never
other=$(fpr_of other@test.invalid)
# revoked: a primary key whose signing subkey is revoked after signing.
g --quick-gen-key 'Test Revoked <revoked@test.invalid>' ed25519 cert never
revoked=$(fpr_of revoked@test.invalid)
g --quick-add-key "$revoked" ed25519 sign never
# expired: a key made 30 days ago whose signing subkey expired 100 s after it was made, and signed after that.
p=$(($(date +%s) - 30 * 86400))
g --faked-system-time "$p!" --quick-gen-key 'Test Expired <expired@test.invalid>' ed25519 cert never
expired=$(fpr_of expired@test.invalid)
g --faked-system-time "$p!" --quick-add-key "$expired" ed25519 sign never

for k in owner rsa other revoked expired both; do
  echo "${!k}" > "keys/$k.fpr"
done

base=https://github.com/dashpay/dashpay-desktop/releases/download
good() {
  jq -n --arg v "${1:-1.0.1}" --arg base "$base" '{
    schema: 1, product: "dashpay-desktop", channel: "stable", version: $v,
    released: "2026-12-05T17:00:00Z", expires: "2027-06-03T17:00:00Z",
    platforms: {
      "linux-x86_64-appimage": {url: "\($base)/v\($v)/dashpay-desktop-\($v)-linux-x86_64.AppImage",
        sha256: "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae", size: 3},
      "windows-x86_64-nsis": {url: "\($base)/v\($v)/dashpay-desktop-\($v)-windows-x64-setup.exe",
        sha256: "fcde2b2edba56bf408601fb721fe9b5c338d10ee429ea04fae5511b68fbf8fb9", size: 3},
      "darwin-aarch64-app": {url: "\($base)/v\($v)/dashpay-desktop-\($v)-macos-universal.app.tar.gz",
        sha256: "baa5a0964d3320fbc0c6a922140453c8513ea24ab8fd0577034804a967248096", size: 3},
      "darwin-x86_64-app": {url: "\($base)/v\($v)/dashpay-desktop-\($v)-macos-universal.app.tar.gz",
        sha256: "baa5a0964d3320fbc0c6a922140453c8513ea24ab8fd0577034804a967248096", size: 3}}}'
}
variant() { good "${3:-1.0.1}" | jq "$2" > "manifests/$1.json"; }

good > manifests/good.json
variant channel-candidate '.channel = "candidate"'
variant product-other '.product = "other-app"'
variant schema-2 '.schema = 2'
variant unknown-field '.extra = true'
variant platform-unknown-field '.platforms["linux-x86_64-appimage"].extra = 1'
variant version-same . 1.0.0
variant version-older . 0.9.0
variant version-prerelease . 1.0.1-rc.1
variant version-build . 1.0.1+build.5
variant expired '.expires = "2026-12-05T17:59:59Z"'
variant not-yet-released '.released = "2026-12-05T19:00:01Z"'
variant validity-too-long '.expires = "2027-12-07T17:00:00Z"'
variant expires-before-released '.expires = "2026-12-05T16:00:00Z"'
variant time-not-utc '.released = "2026-12-05T18:00:00+01:00"'
variant time-fraction '.released = "2026-12-05T17:00:00.5Z"'
variant url-other-host '.platforms["linux-x86_64-appimage"].url = "https://example.com/v1.0.1/dashpay-desktop-1.0.1-linux-x86_64.AppImage"'
variant url-other-tag '.platforms["linux-x86_64-appimage"].url = "'$base'/v1.0.0/dashpay-desktop-1.0.0-linux-x86_64.AppImage"'
variant url-subpath '.platforms["linux-x86_64-appimage"].url = "'$base'/v1.0.1/x/../dashpay-desktop-1.0.1-linux-x86_64.AppImage"'
variant url-query '.platforms["linux-x86_64-appimage"].url = "'$base'/v1.0.1/dashpay-desktop-1.0.1-linux-x86_64.AppImage?x=1"'
variant url-http '.platforms["linux-x86_64-appimage"].url = "http://github.com/dashpay/dashpay-desktop/releases/download/v1.0.1/dashpay-desktop-1.0.1-linux-x86_64.AppImage"'
variant platform-missing 'del(.platforms["linux-x86_64-appimage"])'
variant size-zero '.platforms["linux-x86_64-appimage"].size = 0'
variant size-huge '.platforms["linux-x86_64-appimage"].size = 1073741825'
variant sha-uppercase '.platforms["linux-x86_64-appimage"].sha256 |= ascii_upcase'
variant sha-short '.platforms["linux-x86_64-appimage"].sha256 = "2c26b46b"'

sub=$(sub_of "$owner")
for f in manifests/*.json; do
  g --local-user "$sub!" --armor --detach-sign --output "$f.asc" "$f"
done
m=manifests/good.json
g --local-user "$sub!" --detach-sign --output "$m.bin.sig" "$m"
g --local-user "$rsa!" --armor --detach-sign --output "$m.rsa.asc" "$m"
g --local-user "$other!" --armor --detach-sign --output "$m.other.asc" "$m"
g --local-user "$sub!" --digest-algo SHA1 --armor --detach-sign --output "$m.sha1.asc" "$m"
g --local-user "$sub!" --textmode --armor --detach-sign --output "$m.text.asc" "$m"
g --local-user "$sub!" --local-user "$other!" --armor --detach-sign --output "$m.two.asc" "$m"
g --local-user "$sub!" --armor --clearsign --output "$m.clearsigned.asc" "$m"
g --local-user "$both!" --armor --detach-sign --output "$m.both-primary.asc" "$m"
g --local-user "$(sub_of "$both")!" --armor --detach-sign --output "$m.both-subkey.asc" "$m"
rsub=$(sub_of "$revoked")
g --local-user "$rsub!" --armor --detach-sign --output "$m.revoked.asc" "$m"
esub=$(sub_of "$expired")
g --faked-system-time "$((p + 200))!" --local-user "$esub!" --armor --detach-sign --output "$m.expired-key.asc" "$m"
g --faked-system-time "$((p + 50))!" --local-user "$esub!" --armor --detach-sign --output "$m.before-expiry.asc" "$m"

# Revoke and expire those subkeys after they signed.
printf 'key 1\nrevkey\ny\n1\n\ny\nsave\n' |
  gpg --batch --yes --pinentry-mode loopback --passphrase '' --command-fd 0 --status-fd 2 --edit-key "$revoked" 2>/dev/null
g --faked-system-time "$((p + 10))!" --quick-set-expire "$expired" seconds=90 "$esub"

for k in owner rsa other revoked both; do
  gpg --armor --export-options export-minimal --export "${!k}" > "keys/$k.asc"
done
# export-minimal drops an expired subkey.
gpg --armor --export "$expired" > keys/expired.asc
gpg --armor --export-options export-minimal --export "$owner" "$other" > keys/owner-and-other.asc
echo "gen.sh: wrote $(ls manifests | wc -l) manifest files and $(ls keys | wc -l) key files"
