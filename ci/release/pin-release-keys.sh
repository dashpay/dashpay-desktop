#!/usr/bin/env bash
# Pin the release signer's public keys in this checkout (docs/release/STABLE-SIGNING.md). It reads
# public keys only, writes nothing secret, and changes nothing until every check has passed.
#
#   ci/release/pin-release-keys.sh [--pgp-fpr <40-hex primary fingerprint>] [--pgp-backup-fpr <40-hex primary fingerprint>]
#
# --pgp-fpr         exports that key's public part from the local GnuPG keyring into docs/release/release-key.asc and
#                   sets pgp_fingerprint in docs/release/signing-identities.json: the release key, which signs
#                   SHA256SUMS.asc and stable update manifests.
# --pgp-backup-fpr  the same into docs/release/release-backup-key.asc and pgp_backup_fingerprint: the backup key, which
#                   stable apps also accept on an update manifest (docs/release/STABLE-UPDATES.md).
# Each key must be able to sign, must not be, carry, or share key material with CI's candidate key
# (ci_pgp_fingerprint), and the two must be different keys. Re-run it after extending a key's expiry, so the next
# builds pin the refreshed export.
set -euo pipefail

pgp_fpr=
backup_fpr=
while (($#)); do
  case "$1" in
    --pgp-fpr) pgp_fpr=${2:?}; shift 2 ;;
    --pgp-backup-fpr) backup_fpr=${2:?}; shift 2 ;;
    *) echo "pin-release-keys: unknown option: $1" >&2; exit 1 ;;
  esac
done

die() { echo "pin-release-keys: $*" >&2; exit 1; }

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
ids="$root/docs/release/signing-identities.json"
key_asc="$root/docs/release/release-key.asc"
backup_asc="$root/docs/release/release-backup-key.asc"
ci_key_asc="$root/docs/release/ci-release-key.asc"

[[ -n "$pgp_fpr$backup_fpr" ]] || die "pass --pgp-fpr, --pgp-backup-fpr, or both"
command -v jq >/dev/null 2>&1 || die "jq is required"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

norm() { tr -d ' ' <<<"$1" | tr '[:lower:]' '[:upper:]'; }
ci_fpr=$(jq -r '.ci_pgp_fingerprint // "" | ascii_upcase' "$ids")
# The same key material under another creation time has another fingerprint but the same keygrip.
grep -qx -- '-----BEGIN PGP PUBLIC KEY BLOCK-----' "$ci_key_asc" 2>/dev/null ||
  die "cannot read CI's candidate public key $ci_key_asc to compare key material"
gpg --show-keys --with-colons --with-keygrip "$ci_key_asc" | awk -F: '$1 == "grp" { print $10 }' | sort -u > "$work/ci.grp"
[[ -s "$work/ci.grp" ]] || die "no keygrip in $ci_key_asc"

# export_key FPR NAME: checks the key and exports its public part to $work/NAME.asc.
export_key() {
  local fpr=$1 name=$2 out="$work/$2.asc" primary
  [[ "$fpr" =~ ^[0-9A-F]{40}$ ]] || die "$fpr: pass the 40-hex primary fingerprint"
  [[ "$fpr" != "$ci_fpr" ]] || die "$fpr is CI's candidate key (ci_pgp_fingerprint); the release keys are keys of their own"
  gpg --armor --export-options export-minimal --export "$fpr" > "$out"
  [[ -s "$out" ]] || die "no public key $fpr in the local GnuPG keyring"
  ! grep -q 'PRIVATE KEY' "$out" || die "the export of $fpr holds a private key; refusing"
  gpg --show-keys --with-colons "$out" > "$work/$name.colons"
  [[ $(awk -F: '$1 == "pub"' "$work/$name.colons" | wc -l | tr -d ' ') == 1 ]] || die "the export of $fpr holds more than one primary key"
  primary=$(awk -F: '$1 == "pub" { p = 1; next } p && $1 == "fpr" { print toupper($10); exit }' "$work/$name.colons")
  [[ "$primary" == "$fpr" ]] || die "exported primary key is $primary, not $fpr (pass the primary key's fingerprint)"
  awk -F: '$1 == "pub" { print $12 }' "$work/$name.colons" | grep -q S || die "$fpr has no usable signing key (expired, revoked, or no [S] subkey)"
  ! awk -F: '$1 == "fpr" { print toupper($10) }' "$work/$name.colons" | grep -qx "$ci_fpr" ||
    die "$fpr carries CI's candidate key as a subkey; CI must never hold a key that verifies as a release key"
  gpg --show-keys --with-colons --with-keygrip "$out" | awk -F: '$1 == "grp" { print $10 }' | sort -u > "$work/$name.grp"
  [[ -z "$(comm -12 "$work/ci.grp" "$work/$name.grp")" ]] ||
    die "$fpr shares key material with CI's candidate key (docs/release/ci-release-key.asc)"
}

cp "$ids" "$work/ids.json"
if [[ -n "$pgp_fpr" ]]; then
  pgp_fpr=$(norm "$pgp_fpr")
  export_key "$pgp_fpr" release
  jq --arg f "$pgp_fpr" '.pgp_fingerprint = $f' "$work/ids.json" > "$work/ids.t" && mv "$work/ids.t" "$work/ids.json"
fi
if [[ -n "$backup_fpr" ]]; then
  backup_fpr=$(norm "$backup_fpr")
  export_key "$backup_fpr" backup
  jq --arg f "$backup_fpr" '.pgp_backup_fingerprint = $f' "$work/ids.json" > "$work/ids.t" && mv "$work/ids.t" "$work/ids.json"
fi
[[ "$(jq -r '.pgp_fingerprint // "" | ascii_upcase' "$work/ids.json")" != "$(jq -r '.pgp_backup_fingerprint // "-" | ascii_upcase' "$work/ids.json")" ]] ||
  die "the backup key is the release key; the backup is a key of its own"
# The key not pinned in this run is the one already committed.
for pair in "release:$key_asc" "backup:$backup_asc"; do
  name=${pair%%:*} asc=${pair#*:}
  if [[ ! -s "$work/$name.grp" ]] && grep -qx -- '-----BEGIN PGP PUBLIC KEY BLOCK-----' "$asc" 2>/dev/null; then
    gpg --show-keys --with-colons --with-keygrip "$asc" | awk -F: '$1 == "grp" { print $10 }' | sort -u > "$work/$name.grp"
  fi
done
if [[ -s "$work/release.grp" && -s "$work/backup.grp" ]]; then
  [[ -z "$(comm -12 "$work/release.grp" "$work/backup.grp")" ]] || die "the release key and the backup key share key material"
fi

# Every check passed: write.
cp "$work/ids.json" "$ids"
if [[ -n "$pgp_fpr" ]]; then
  cp "$work/release.asc" "$key_asc"
  echo "pin-release-keys: pinned release PGP key $pgp_fpr (docs/release/release-key.asc, signing-identities.json)"
fi
if [[ -n "$backup_fpr" ]]; then
  cp "$work/backup.asc" "$backup_asc"
  echo "pin-release-keys: pinned backup PGP key $backup_fpr (docs/release/release-backup-key.asc, signing-identities.json)"
fi
