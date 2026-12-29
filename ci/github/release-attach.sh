#!/usr/bin/env bash
# Attach and verify detached release signatures against an exact unsigned CI build, producing
# the final signed release directory ready for ci/github/release-publish.sh.
#
# Runs with ZERO secrets on either macOS or Linux.
#
#   ci/github/release-attach.sh \
#     --version <X.Y.Z> \
#     --unsigned-dir <dir> \
#     --sigs-dir <dir> \
#     --out-dir <dir> \
#     --signed-dmg <path> \
#     [--identities-file docs/release/signing-identities.json] \
#     [--pgp-pubkey docs/release/release-key.asc] \
#     [--pgp-fingerprint <40-hex>] \
#     [--pgp-backup-pubkey docs/release/release-backup-key.asc] [--pgp-backup-fingerprint <40-hex>] \
#     [--ci-signed [--ci-pgp-pubkey docs/release/ci-release-key.asc] [--ci-pgp-fingerprint <40-hex>]] \
#     [--apple-team-id <10-alnum>] \
#     [--win-leaf-hash <sha256:64-hex>] \
#     [--win-signer-org <organization> --win-signer-eku <OID>] \
#     [--win-ca-file <path>] \
#     [--skip-win-chain-verify] \
#     [--allow-non-darwin]
#
# Pinned signer identities (PGP public key + primary fingerprint, Apple Team ID, Windows leaf
# cert SHA-256) are loaded from the main repository at the tag (docs/release/signing-identities.json
# and docs/release/release-key.asc) and NEVER from --sigs-dir. All three identities fail closed
# until populated.
#
# --ci-signed: the signatures were made by release-sign.yml. SHA256SUMS.asc is then checked against CI's own
# key (ci_pgp_fingerprint, docs/release/ci-release-key.asc) and only for a release candidate. Without the flag
# the release key is the only one accepted, so a signature by the key CI holds never verifies a stable release
# or a locally signed candidate. The two pins must be two different keys.
#
# The Windows signer is pinned one of two ways, never both:
#   windows_leaf_sha256   the SHA-256 of one long-lived leaf certificate (a hardware token, a CA-issued
#                         certificate in a cloud HSM);
#   windows_signer        {"organization": <name>, "eku": <OID>} for a service that issues a new
#                         short-lived leaf every day (Azure Artifact Signing): the signing leaf must name
#                         exactly that organization (O), carry the Code Signing usage and that identity's own
#                         EKU, and chain to a root in --win-ca-file, which is then required and is also the
#                         only trust for the timestamp (docs/release/CI-SIGNING.md).
#
# Must run on macOS (Darwin) for codesign, spctl, stapler, and .dmg layout verification; non-Darwin
# hosts fail closed unless --allow-non-darwin is explicitly passed (for Linux test suites only).
#
# Layout expected in --sigs-dir (mirroring dashpay/dash-detached-sigs):
#   unsigned.SHA256SUMS                                    # binds sigs to the exact unsigned CI build
#   win/dashpay-desktop-<ver>-windows-x64-setup.exe.pem        # osslsigncode detached PEM signature
#   osx/DashPay Desktop.app/manifest.json (+ .cs, CodeResources) # macos-detached-sig.py payload
#   SHA256SUMS                                             # final hashes of all 8 release files
#   SHA256SUMS.asc                                         # detached armored PGP signature over SHA256SUMS
#   stable/stable-update.json, stable/stable-update.json.asc # the signed stable update manifest (stable only)
#
# A stable release carries no latest.json and no minisign signature: an updater/ directory is refused. Its macOS
# app archive (.app.tar.gz, packed here from the signed app) is in SHA256SUMS, and its stable update manifest
# (scripts/sign-stable-release.sh, docs/release/STABLE-UPDATES.md) is required, verified against the release key and
# the backup key (--pgp-backup-pubkey, pgp_backup_fingerprint), and goes to the feed with the app archive.
# A release candidate (--version X.Y.Z-rc.N, docs/release/RC-SIGNING.md) has neither: no .app.tar.gz, no stable/,
# and SHA256SUMS lists the 7 bundles and SBOMs.
set -euo pipefail
umask 022

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
repo_root=$(cd "$here/../.." && pwd)

version=
unsigned_dir=
sigs_dir=
out_dir=
signed_dmg=
identities_file="$repo_root/docs/release/signing-identities.json"
pgp_pubkey="$repo_root/docs/release/release-key.asc"
pgp_backup_pubkey="$repo_root/docs/release/release-backup-key.asc"
pgp_backup_fingerprint=
pgp_fingerprint=
ci_signed=0
ci_pgp_pubkey="$repo_root/docs/release/ci-release-key.asc"
ci_pgp_fingerprint=
apple_team_id=
win_ca_file=
win_leaf_hash=
win_signer_org=
win_signer_eku=
skip_win_chain_verify=0
allow_non_darwin=0

while (($#)); do
  case "$1" in
    --version) version=${2:?}; shift 2 ;;
    --unsigned-dir) unsigned_dir=${2:?}; shift 2 ;;
    --sigs-dir) sigs_dir=${2:?}; shift 2 ;;
    --out-dir) out_dir=${2:?}; shift 2 ;;
    --signed-dmg) signed_dmg=${2:?}; shift 2 ;;
    --identities-file) identities_file=${2:?}; shift 2 ;;
    --pgp-pubkey) pgp_pubkey=${2:?}; shift 2 ;;
    --pgp-backup-pubkey) pgp_backup_pubkey=${2:?}; shift 2 ;;
    --pgp-backup-fingerprint) pgp_backup_fingerprint=${2:?}; shift 2 ;;
    --pgp-fingerprint) pgp_fingerprint=${2:?}; shift 2 ;;
    --ci-signed) ci_signed=1; shift ;;
    --ci-pgp-pubkey) ci_pgp_pubkey=${2:?}; shift 2 ;;
    --ci-pgp-fingerprint) ci_pgp_fingerprint=${2:?}; shift 2 ;;
    --apple-team-id) apple_team_id=${2:?}; shift 2 ;;
    --win-ca-file) win_ca_file=${2:?}; shift 2 ;;
    --win-leaf-hash) win_leaf_hash=${2:?}; shift 2 ;;
    --win-signer-org) win_signer_org=${2:?}; shift 2 ;;
    --win-signer-eku) win_signer_eku=${2:?}; shift 2 ;;
    --skip-win-chain-verify) skip_win_chain_verify=1; shift ;;
    --allow-non-darwin) allow_non_darwin=1; shift ;;
    *) echo "release-attach: unknown option: $1" >&2; exit 1 ;;
  esac
done

die() { echo "release-attach: $*" >&2; exit 1; }

# The signed app's entitlements grant the camera (Scan with Camera): the key, set to <true/>.
has_camera_entitlement() {
  local ents re='<key>com\.apple\.security\.device\.camera</key>[[:space:]]*<true/>'
  ents=$(codesign -d --entitlements - --xml "$1" 2>/dev/null) || return 1
  [[ $ents =~ $re ]]
}

# N4: Fail closed off macOS unless --allow-non-darwin is explicitly requested (Linux tests only).
if [[ "$(uname -s)" != Darwin ]] && ((!allow_non_darwin)); then
  die "macOS codesign, spctl, stapler, and .dmg layout verification require macOS (pass --allow-non-darwin only for Linux test suites, never for publishing)"
fi

[[ -n "$version" && "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]] || die "--version must be X.Y.Z or X.Y.Z-rc.N"
rc=0
[[ "$version" != *-rc.* ]] || rc=1
[[ -d "$unsigned_dir" && ! -L "$unsigned_dir" ]] || die "--unsigned-dir $unsigned_dir does not exist"
[[ -d "$sigs_dir" && ! -L "$sigs_dir" ]] || die "--sigs-dir $sigs_dir does not exist"
[[ -n "$out_dir" ]] || die "--out-dir is required"
[[ -n "$signed_dmg" && -f "$signed_dmg" && ! -L "$signed_dmg" ]] || die "missing signed macOS .dmg (pass --signed-dmg <path>)"

# H1: Refuse any symlink anywhere inside --sigs-dir (or --unsigned-dir) before reading any file.
if find "$sigs_dir" -type l -print -quit | grep -q .; then
  die "refusing sigs directory containing symlinks ($sigs_dir)"
fi
if find "$unsigned_dir" -type l -print -quit | grep -q .; then
  die "refusing unsigned directory containing symlinks ($unsigned_dir)"
fi

# H2 / M4 / Decision 5: Load pinned signer identities from the main repo at the tag and fail closed.
if [[ -f "$identities_file" ]]; then
  [[ ! -L "$identities_file" ]] || die "refusing symlink identities file $identities_file"
  [[ -n "$pgp_fingerprint" ]] || pgp_fingerprint=$(jq -r '.pgp_fingerprint // empty' "$identities_file")
  [[ -n "$pgp_backup_fingerprint" ]] || pgp_backup_fingerprint=$(jq -r '.pgp_backup_fingerprint // empty' "$identities_file")
  [[ -n "$ci_pgp_fingerprint" ]] || ci_pgp_fingerprint=$(jq -r '.ci_pgp_fingerprint // empty' "$identities_file")
  [[ -n "$apple_team_id" ]] || apple_team_id=$(jq -r '.apple_team_id // empty' "$identities_file")
  [[ -n "$win_leaf_hash" ]] || win_leaf_hash=$(jq -r '.windows_leaf_sha256 // empty' "$identities_file")
  [[ -n "$win_signer_org" ]] || win_signer_org=$(jq -r '.windows_signer.organization? // empty' "$identities_file")
  [[ -n "$win_signer_eku" ]] || win_signer_eku=$(jq -r '.windows_signer.eku? // empty' "$identities_file")
fi

norm_fpr() { printf '%s' "$1" | tr -d '[:space:]' | tr '[:lower:]' '[:upper:]'; }
ci_fpr=$(norm_fpr "$ci_pgp_fingerprint")
if [[ "$ci_fpr" =~ ^[0-9A-F]{40}$ && "$ci_fpr" == "$(norm_fpr "$pgp_fingerprint")" ]]; then
  die "ci_pgp_fingerprint is the release key's fingerprint: CI holds a key of its own, never the release key or a subkey of it (docs/release/signing-identities.json)"
fi
if ((ci_signed)); then
  ((rc)) || die "--ci-signed on stable version $version: CI signs release candidates only, and its key never verifies a stable release"
  [[ "$ci_fpr" =~ ^[0-9A-F]{40}$ ]] ||
    die "pinned CI PGP fingerprint must be 40 hex chars (got '${ci_pgp_fingerprint:-<empty>}'; populate ci_pgp_fingerprint in docs/release/signing-identities.json)"
  pgp_fingerprint=$ci_fpr
  pgp_pubkey=$ci_pgp_pubkey
fi

want_fpr=$(norm_fpr "$pgp_fingerprint")
[[ "$want_fpr" =~ ^[0-9A-F]{40}$ ]] ||
  die "pinned PGP primary fingerprint must be 40 hex chars (got '${pgp_fingerprint:-<empty>}'; populate docs/release/signing-identities.json)"

[[ "$apple_team_id" =~ ^[A-Z0-9]{10}$ ]] ||
  die "pinned Apple Team ID must be 10 uppercase alphanumerics (got '${apple_team_id:-<empty>}'; populate docs/release/signing-identities.json)"

win_leaf_hash=$(printf '%s' "$win_leaf_hash" | tr '[:upper:]' '[:lower:]')
win_pin=leaf
if [[ -n "$win_signer_org$win_signer_eku" ]]; then
  win_pin=signer
  [[ ! "$win_leaf_hash" =~ ^sha256:[0-9a-f]{64}$ ]] ||
    die "pin the Windows signer by windows_leaf_sha256 or by windows_signer, not both (docs/release/signing-identities.json)"
  [[ -n "$win_signer_org" && "$win_signer_org" != *REPLACE_* && "$win_signer_org" != *$'\n'* ]] ||
    die "pinned windows_signer.organization must be the signer's organization name (got '${win_signer_org:-<empty>}'; populate docs/release/signing-identities.json)"
  # The EKU of one validated identity (four arcs under 1.3.6.1.4.1.311.97), never one every customer's
  # certificate carries (1.3.6.1.4.1.311.97.1.0) and never Code Signing itself.
  [[ "$win_signer_eku" =~ ^1\.3\.6\.1\.4\.1\.311\.97\.[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]] ||
    die "pinned windows_signer.eku must be the identity's own EKU, 1.3.6.1.4.1.311.97.<a>.<b>.<c>.<d> (got '${win_signer_eku:-<empty>}'; populate docs/release/signing-identities.json)"
  [[ -n "$win_ca_file" ]] ||
    die "windows_signer needs --win-ca-file: an organization and an EKU identify the signer only under a pinned root (populate docs/release/windows-ca.pem)"
  win_leaf_hash=
else
  [[ "$win_leaf_hash" =~ ^sha256:[0-9a-f]{64}$ ]] ||
    die "pinned Windows leaf cert hash must be sha256:<64-hex> (got '${win_leaf_hash:-<empty>}'; populate docs/release/signing-identities.json)"
fi

[[ -n "$pgp_pubkey" && -f "$pgp_pubkey" && ! -L "$pgp_pubkey" ]] ||
  die "pinned PGP public key file not found: ${pgp_pubkey:-<empty>} (populate it at the tag)"

# Never allow the PGP public key to come from inside --sigs-dir.
python3 - "$pgp_pubkey" "$sigs_dir" <<'PY' || die "refusing PGP public key loaded from inside --sigs-dir ($pgp_pubkey)"
import os, sys
from pathlib import Path
pub = Path(os.path.realpath(sys.argv[1]))
sigs = Path(os.path.realpath(sys.argv[2]))
try:
    pub.relative_to(sigs)
    sys.exit(1)
except ValueError:
    sys.exit(0)
PY

sha256_check() {
  local sums=$1 dir=$2
  if command -v sha256sum >/dev/null 2>&1; then
    (cd "$dir" && sha256sum -c "$sums")
  else
    (cd "$dir" && shasum -a 256 -c "$sums")
  fi
}

sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}

work=$(mktemp -d)
cleanup() {
  if [[ -n "${dmg_mnt:-}" && -d "${dmg_mnt:-}" ]]; then
    hdiutil detach "$dmg_mnt" >/dev/null 2>&1 || true
  fi
  if [[ -n "${gpg_tmp:-}" && -d "${gpg_tmp:-}" ]]; then
    GNUPGHOME=$gpg_tmp gpgconf --kill all >/dev/null 2>&1 || true
    rm -rf "$gpg_tmp"
  fi
  rm -rf "$work"
}
trap cleanup EXIT

# 0. The stable update manifest (docs/release/STABLE-UPDATES.md): the owner signed it before publication, and it goes
# on the release with everything else (published releases are immutable). Checked here as the app checks it, before
# anything is attached: signed by the release key or the backup key, with a signing subkey when the key has one and
# with its primary key only when it has none (the release key signs with its primary, the backup with its subkey),
# as one binary SHA-2/SHA-3 signature; exact fields; this version's URLs; current; the payload hashes of the final
# SHA256SUMS. The sizes and hashes of the attached files are checked again once they exist (step 7).
# No minisign feed on any release from these signatures: no latest.json (0.3.0 installs trust a compromised key for it).
if [[ -e "$sigs_dir/updater" ]]; then
  ((!rc)) || die "$sigs_dir/updater on release candidate $version: a candidate publishes no updater feed"
  die "$sigs_dir/updater on stable $version: a stable release carries no latest.json; its update manifest is stable/ (scripts/sign-stable-release.sh)"
fi
stable_dir="$sigs_dir/stable"
stable_url="https://github.com/dashpay/dashpay-desktop/releases/download/v$version/"
stable_linux=dashpay-desktop-$version-linux-x86_64.AppImage
stable_win=dashpay-desktop-$version-windows-x64-setup.exe
stable_mac=dashpay-desktop-$version-macos-universal.app.tar.gz
if ((rc)); then
  [[ ! -e "$stable_dir" ]] || die "$stable_dir on release candidate $version: a candidate carries no stable update manifest"
else
  for f in stable-update.json stable-update.json.asc; do
    [[ -f "$stable_dir/$f" && -s "$stable_dir/$f" ]] ||
      die "missing $stable_dir/$f: a stable release carries the signed stable update manifest, or installed copies find none (scripts/sign-stable-release.sh)"
  done
  [[ -z "$(find "$stable_dir" -mindepth 1 ! -name stable-update.json ! -name stable-update.json.asc -print -quit)" ]] ||
    die "$stable_dir holds more than stable-update.json and stable-update.json.asc"
  want_backup=$(norm_fpr "$pgp_backup_fingerprint")
  [[ "$want_backup" =~ ^[0-9A-F]{40}$ ]] ||
    die "pinned PGP backup fingerprint must be 40 hex chars (got '${pgp_backup_fingerprint:-<empty>}'; populate pgp_backup_fingerprint in docs/release/signing-identities.json)"
  [[ "$want_backup" != "$want_fpr" && "$want_backup" != "$ci_fpr" ]] ||
    die "pgp_backup_fingerprint must be a key of its own, neither the release key nor CI's key"
  [[ -n "$pgp_backup_pubkey" && -f "$pgp_backup_pubkey" && ! -L "$pgp_backup_pubkey" ]] ||
    die "pinned PGP backup public key file not found: ${pgp_backup_pubkey:-<empty>}"
  case "$(cd "$(dirname "$pgp_backup_pubkey")" && pwd -P)/" in
    "$(cd "$sigs_dir" && pwd -P)/"*) die "refusing PGP backup public key loaded from inside --sigs-dir ($pgp_backup_pubkey)" ;;
  esac
  man_home=$(umask 077 && mktemp -d /tmp/dwgpm.XXXXXX)
  man_keys="$work/stable-keys.gpg"
  : > "$man_keys"
  # What the files hold decides nothing: a signature counts only by the pinned fingerprints below.
  for asc in "$pgp_pubkey" "$pgp_backup_pubkey"; do
    grep -qx -- '-----BEGIN PGP PUBLIC KEY BLOCK-----' "$asc" || die "$asc holds no armored public key"
    ! grep -q 'PRIVATE KEY' "$asc" || die "$asc holds a private key"
    GNUPGHOME=$man_home gpg --batch --quiet --dearmor --output - "$asc" >> "$man_keys" || die "cannot dearmor $asc"
  done
  # primary_signs ASC: the key in ASC has no signing subkey, so its primary key signs (as the app decides).
  primary_signs() {
    ! GNUPGHOME=$man_home gpg --batch --quiet --with-colons --show-keys "$1" 2>/dev/null |
      awk -F: '$1 == "sub" && $12 ~ /[sS]/ { found = 1 } END { exit !found }'
  }
  release_primary_signs=0
  backup_primary_signs=0
  primary_signs "$pgp_pubkey" && release_primary_signs=1
  primary_signs "$pgp_backup_pubkey" && backup_primary_signs=1
  GNUPGHOME=$man_home gpgconf --kill all >/dev/null 2>&1 || true
  rm -rf "$man_home"
  man_status="$work/stable-gpgv.status"
  man_rc=0
  gpgv --keyring "$man_keys" --status-fd 3 "$stable_dir/stable-update.json.asc" "$stable_dir/stable-update.json" \
    3>"$man_status" >/dev/null 2>"$work/stable-gpgv.err" || man_rc=$?
  if ((man_rc)) || grep -qE '^\[GNUPG:\] (REVKEYSIG|KEYREVOKED|EXPKEYSIG|EXPSIG|BADSIG|ERRSIG)( |$)' "$man_status" ||
    ! grep -qE '^\[GNUPG:\] GOODSIG( |$)' "$man_status" || [[ $(grep -cE '^\[GNUPG:\] VALIDSIG ' "$man_status") != 1 ]]; then
    cat "$work/stable-gpgv.err" "$man_status" >&2 || true
    die "stable-update.json.asc is not one good signature by the pinned release key or backup key"
  fi
  read -r man_signer man_hash man_class man_primary < <(awk '$2 == "VALIDSIG" { print toupper($3), $10, $11, toupper($12) }' "$man_status")
  [[ "$man_class" == 00 ]] || die "stable-update.json.asc is not a binary signature (class $man_class); the app refuses it"
  [[ " 8 9 10 12 14 " == *" $man_hash "* ]] || die "stable-update.json.asc uses hash algorithm $man_hash; the app takes SHA-256/384/512 and SHA3-256/512"
  if [[ "$man_primary" == "$want_fpr" ]] && { [[ "$man_signer" != "$want_fpr" ]] || ((release_primary_signs)); }; then
    :
  elif [[ "$man_primary" == "$want_backup" ]] && { [[ "$man_signer" != "$want_backup" ]] || ((backup_primary_signs)); }; then
    :
  else
    die "stable-update.json.asc is signed by $man_signer (primary $man_primary): only a pinned key may sign it, with its signing subkey when it has one"
  fi
  sums_hash() { awk -v f="$1" '$2 == f { print $1 }' "$sigs_dir/SHA256SUMS"; }
  jq -e --arg v "$version" --arg p "$stable_url" --argjson now "$(date -u +%s)" \
    --arg lu "$stable_linux" --arg ls "$(sums_hash "$stable_linux")" \
    --arg wu "$stable_win" --arg ws "$(sums_hash "$stable_win")" \
    --arg mu "$stable_mac" --arg ms "$(sums_hash "$stable_mac")" '
    def t: type == "string" and test("^[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9]{2}:[0-9]{2}:[0-9]{2}Z$");
    def entry($u; $s): type == "object" and (keys == ["sha256", "size", "url"]) and .url == ($p + $u)
      and (.sha256 | type == "string" and test("^[0-9a-f]{64}$")) and .sha256 == $s
      and (.size | type == "number" and . == floor and . > 0 and . <= 536870912);
    type == "object"
    and (keys == ["channel", "expires", "platforms", "product", "released", "schema", "version"])
    and .schema == 1 and .product == "dashpay-desktop" and .channel == "stable" and .version == $v
    and (.released | t) and (.expires | t)
    and (.released | fromdate) <= $now + 3600 and (.expires | fromdate) > $now
    and (.released | fromdate) < (.expires | fromdate)
    and (.expires | fromdate) <= (.released | fromdate) + 366 * 86400
    and (.platforms | type == "object" and keys == ["darwin-aarch64-app", "darwin-x86_64-app", "linux-x86_64-appimage", "windows-x86_64-nsis"])
    and (.platforms["linux-x86_64-appimage"] | entry($lu; $ls))
    and (.platforms["windows-x86_64-nsis"] | entry($wu; $ws))
    and (.platforms["darwin-aarch64-app"] | entry($mu; $ms))
    and .platforms["darwin-x86_64-app"] == .platforms["darwin-aarch64-app"]' "$stable_dir/stable-update.json" >/dev/null ||
    die "stable-update.json is not a current manifest of $version whose hashes are SHA256SUMS's (the app would refuse it)"
  echo "release-attach: verified stable-update.json and its signature (key $man_signer, primary $man_primary)"
fi

# 1. Verify unsigned CI build matches sigs/unsigned.SHA256SUMS byte-for-byte with CI's copy (N5) and by hash.
ci_unsigned_sums="$unsigned_dir/unsigned.SHA256SUMS"
unsigned_sums="$sigs_dir/unsigned.SHA256SUMS"
[[ -s "$ci_unsigned_sums" ]] || die "missing CI unsigned.SHA256SUMS at $ci_unsigned_sums"
[[ -s "$unsigned_sums" ]] || die "missing $unsigned_sums"
cmp -s "$ci_unsigned_sums" "$unsigned_sums" ||
  die "sigs/unsigned.SHA256SUMS differs from CI's attested unsigned.SHA256SUMS ($ci_unsigned_sums)"
unsigned_sums_abs=$(cd "$(dirname "$unsigned_sums")" && pwd)/$(basename "$unsigned_sums")
echo "release-attach: verifying unsigned CI inputs against unsigned.SHA256SUMS (byte-identical to CI copy)"
sha256_check "$unsigned_sums_abs" "$unsigned_dir"

dist_out="$out_dir/dist"
feed_out="$out_dir/feed"
rm -rf "$dist_out" "$feed_out"
mkdir -p "$dist_out" "$feed_out"

# 2. Copy the 5 unchanged CI files (Linux bundles + SBOMs).
for suffix in linux-x86_64.AppImage linux-amd64.deb linux-x86_64.flatpak sbom-rust.cdx.json sbom-npm.cdx.json; do
  src="$unsigned_dir/dashpay-desktop-$version-$suffix"
  [[ -f "$src" ]] || die "missing unsigned CI file $src"
  cp "$src" "$dist_out/"
done

# 3. Windows: attach detached PEM Authenticode signature and verify against pinned leaf hash.
win_name="dashpay-desktop-$version-windows-x64-setup.exe"
win_unsigned="$unsigned_dir/$win_name"
win_sig="$sigs_dir/win/$win_name.pem"
win_signed="$dist_out/$win_name"
[[ -f "$win_unsigned" ]] || die "missing unsigned Windows installer $win_unsigned"
[[ -s "$win_sig" ]] || die "missing detached Windows signature $win_sig"
command -v osslsigncode >/dev/null 2>&1 || die "osslsigncode is required to attach/verify Windows signatures"

attach_help=$(osslsigncode attach-signature --help 2>&1 || true)

# windows_signer: the one certificate in the signature that names the pinned organization and carries the
# Code Signing usage and the pinned EKU becomes the required leaf, so osslsigncode proves below that it is
# the signer.
if [[ "$win_pin" == signer ]]; then
  win_leaf_hash=$(python3 "$here/windows-signer-leaf.py" "$win_sig" "$win_signer_org" "$win_signer_eku") ||
    die "no certificate in $win_sig matches the pinned windows_signer ($win_signer_org, EKU $win_signer_eku)"
  [[ "$win_leaf_hash" =~ ^sha256:[0-9a-f]{64}$ ]] || die "windows-signer-leaf.py returned no leaf hash"
fi

attach_args=(attach-signature -in "$win_unsigned" -sigin "$win_sig" -out "$win_signed")
pin_args=(--exe "$win_signed")
if [[ "$win_pin" == signer ]]; then
  pin_args+=(--signer-org "$win_signer_org" --signer-eku "$win_signer_eku" --expect-leaf "$win_leaf_hash")
else
  pin_args+=(--leaf-hash "$win_leaf_hash")
fi
if [[ -n "$win_ca_file" ]]; then
  [[ -f "$win_ca_file" && ! -L "$win_ca_file" ]] || die "--win-ca-file not found or is a symlink: $win_ca_file"
  if ! { grep -qx -- '-----BEGIN CERTIFICATE-----' "$win_ca_file" &&
         grep -qx -- '-----END CERTIFICATE-----' "$win_ca_file" &&
         openssl x509 -noout -in "$win_ca_file" >/dev/null 2>&1; }; then
    die "--win-ca-file $win_ca_file contains no valid PEM certificate"
  fi
  python3 - "$win_ca_file" "$sigs_dir" <<'PY' || die "refusing --win-ca-file loaded from inside --sigs-dir ($win_ca_file)"
import os, sys
from pathlib import Path
ca = Path(os.path.realpath(sys.argv[1]))
sigs = Path(os.path.realpath(sys.argv[2]))
try:
    ca.relative_to(sigs)
    sys.exit(1)
except ValueError:
    sys.exit(0)
PY
  # osslsigncode <= 2.13 verifies the cert chain inside attach-signature and requires -CAfile there;
  # >= 2.14 does digest-only attach and accepts -CAfile/-require-leaf-hash on verify only.
  [[ "$attach_help" == *"-CAfile"* ]] && attach_args+=(-CAfile "$win_ca_file")
  pin_args+=(--ca-file "$win_ca_file")
  if [[ "$win_pin" == signer ]]; then
    [[ "$attach_help" == *"-TSA-CAfile"* ]] && attach_args+=(-TSA-CAfile "$win_ca_file")
  fi
fi
[[ "$attach_help" == *"-require-leaf-hash"* ]] && attach_args+=(-require-leaf-hash "$win_leaf_hash")
((!skip_win_chain_verify)) || pin_args+=(--skip-chain-verify)

echo "release-attach: attaching detached Authenticode signature to $win_name"
osslsigncode "${attach_args[@]}"
if [[ "$win_pin" == signer ]]; then
  echo "release-attach: verifying signed $win_name (pinned signer $win_signer_org, EKU $win_signer_eku; today's leaf $win_leaf_hash)"
else
  echo "release-attach: verifying signed $win_name (pinned leaf $win_leaf_hash)"
fi
"$here/windows-verify-pinned.sh" "${pin_args[@]}"

# 4. macOS .app: extract unsigned .app, attach detached signatures, verify, pack deterministic .app.tar.gz.
mac_unsigned_tar="$unsigned_dir/dashpay-desktop-$version-macos-unsigned.tar.gz"
mac_sigs="$sigs_dir/osx/DashPay Desktop.app"
[[ -f "$mac_unsigned_tar" ]] || die "missing unsigned macOS app archive $mac_unsigned_tar"
[[ -f "$mac_sigs/manifest.json" ]] || die "missing macOS detached signatures $mac_sigs/manifest.json"

mkdir -p "$work/mac-unsigned" "$work/mac-signed"
tar -xzf "$mac_unsigned_tar" -C "$work/mac-unsigned"
[[ -d "$work/mac-unsigned/DashPay Desktop.app" ]] || die "$mac_unsigned_tar did not contain DashPay Desktop.app"

echo "release-attach: applying detached macOS signatures to DashPay Desktop.app"
python3 "$here/macos-detached-sig.py" apply "$work/mac-unsigned/DashPay Desktop.app" "$mac_sigs" "$work/mac-signed/DashPay Desktop.app"
python3 "$here/macos-detached-sig.py" verify-signed "$work/mac-signed/DashPay Desktop.app"

# Pin both Apple Developer ID Application cert type (OIDs 1.2.840.113635.100.6.2.6 + .6.1.13) and Team ID.
apple_req="anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] /* exists */ and certificate leaf[field.1.2.840.113635.100.6.1.13] /* exists */ and certificate leaf[subject.OU] = \"$apple_team_id\""
if [[ "$(uname -s)" == Darwin ]]; then
  echo "release-attach: verifying macOS codesign (Developer ID, Team ID $apple_team_id), Gatekeeper (spctl), and notarization staple"
  codesign --verify --deep --strict --verbose=2 -R="$apple_req" "$work/mac-signed/DashPay Desktop.app"
  has_camera_entitlement "$work/mac-signed/DashPay Desktop.app" || die "the signed DashPay Desktop.app lacks the camera entitlement"
  spctl --assess --type execute -vv "$work/mac-signed/DashPay Desktop.app"
  xcrun stapler validate "$work/mac-signed/DashPay Desktop.app"
else
  echo "release-attach: WARNING: skipping macOS codesign/spctl/stapler/.dmg mount verification (--allow-non-darwin)" >&2
fi

if ((!rc)); then
  mac_app_tar="$feed_out/dashpay-desktop-$version-macos-universal.app.tar.gz"
  python3 "$here/macos-detached-sig.py" pack-app "$work/mac-signed/DashPay Desktop.app" "$mac_app_tar"
fi

# 5. macOS .dmg: verify signed .dmg Developer ID cert + Team ID, spctl primary-signature, staple, exact top-level layout, and interior DashPay Desktop.app.
dmg_name="dashpay-desktop-$version-macos-universal.dmg"
if [[ "$(uname -s)" == Darwin ]]; then
  echo "release-attach: verifying $dmg_name signature (Developer ID, Team ID $apple_team_id), spctl primary-signature, staple, top-level layout, and interior .app"
  codesign --verify --verbose=2 -R="$apple_req" "$signed_dmg"
  spctl --assess --type open --context context:primary-signature -vv "$signed_dmg"
  xcrun stapler validate "$signed_dmg"
  dmg_mnt="$work/dmg-mnt"
  mkdir -p "$dmg_mnt"
  hdiutil attach "$signed_dmg" -mountpoint "$dmg_mnt" -nobrowse -readonly >/dev/null
  python3 "$here/macos-detached-sig.py" verify-dmg-layout "$dmg_mnt" "$work/mac-signed/DashPay Desktop.app"
  codesign --verify --deep --strict --verbose=2 -R="$apple_req" "$dmg_mnt/DashPay Desktop.app"
  hdiutil detach "$dmg_mnt" >/dev/null
  dmg_mnt=
fi
cp "$signed_dmg" "$dist_out/$dmg_name"


# 7. Final SHA256SUMS + mandatory pinned PGP SHA256SUMS.asc verification (rejecting revoked/expired keys).
final_sums="$sigs_dir/SHA256SUMS"
final_asc="$sigs_dir/SHA256SUMS.asc"
[[ -s "$final_sums" ]] || die "missing $final_sums"
[[ -s "$final_asc" ]] || die "missing $final_asc"
cp "$final_sums" "$dist_out/SHA256SUMS"
cp "$final_asc" "$dist_out/SHA256SUMS.asc"

expected_names=(
  "dashpay-desktop-$version-linux-amd64.deb"
  "dashpay-desktop-$version-linux-x86_64.AppImage"
  "dashpay-desktop-$version-linux-x86_64.flatpak"
)
((rc)) || expected_names+=("dashpay-desktop-$version-macos-universal.app.tar.gz")
expected_names+=(
  "dashpay-desktop-$version-macos-universal.dmg"
  "dashpay-desktop-$version-sbom-npm.cdx.json"
  "dashpay-desktop-$version-sbom-rust.cdx.json"
  "dashpay-desktop-$version-windows-x64-setup.exe"
)
actual_names=()
while IFS= read -r fname; do
  [[ -n "$fname" ]] && actual_names+=("$fname")
done < <(awk '{print $2}' "$dist_out/SHA256SUMS" | LC_ALL=C sort)
[[ ${#actual_names[@]} -eq ${#expected_names[@]} ]] ||
  die "SHA256SUMS must list ${#expected_names[@]} files, found ${#actual_names[@]}"
for i in "${!expected_names[@]}"; do
  [[ "${actual_names[$i]}" == "${expected_names[$i]}" ]] ||
    die "SHA256SUMS entry mismatch: got '${actual_names[$i]}', expected '${expected_names[$i]}'"
done

while read -r want_hash fname; do
  [[ -n "$want_hash" && -n "$fname" ]] || continue
  if [[ -f "$dist_out/$fname" ]]; then
    got_hash=$(sha256_of "$dist_out/$fname")
  elif [[ -f "$feed_out/$fname" ]]; then
    got_hash=$(sha256_of "$feed_out/$fname")
  else
    die "SHA256SUMS references missing file $fname"
  fi
  [[ "$got_hash" == "$want_hash" ]] || die "SHA-256 mismatch for $fname: got $got_hash, expected $want_hash"
done < "$dist_out/SHA256SUMS"
echo "release-attach: all ${#expected_names[@]} final release files match SHA256SUMS"
if ((!rc)); then
  for pair in "linux-x86_64-appimage:$dist_out/$stable_linux" "windows-x86_64-nsis:$dist_out/$stable_win" "darwin-aarch64-app:$feed_out/$stable_mac"; do
    plat=${pair%%:*} file=${pair#*:}
    size=$(wc -c < "$file" | tr -d ' ')
    jq -e --arg k "$plat" --arg h "$(sha256_of "$file")" --argjson z "$size" \
      '.platforms[$k].sha256 == $h and .platforms[$k].size == $z' "$stable_dir/stable-update.json" >/dev/null ||
      die "stable-update.json's $plat entry does not match the attached ${file##*/} (sha256/size)"
  done
  cp "$stable_dir/stable-update.json" "$stable_dir/stable-update.json.asc" "$feed_out/"
  echo "release-attach: stable-update.json names the attached AppImage, installer and app archive exactly"
fi

command -v gpg >/dev/null 2>&1 || die "gpg is required to verify SHA256SUMS.asc"
# Short /tmp path keeps gpg-agent/keyboxd sockets well under macOS's 104-byte UNIX_PATH_MAX.
gpg_tmp=$(umask 077 && mktemp -d /tmp/dwgpg.XXXXXX)
chmod 700 "$gpg_tmp"
GNUPGHOME=$gpg_tmp gpg --batch --quiet --import "$pgp_pubkey" ||
  die "failed to import pinned PGP public key from $pgp_pubkey"

gpg_status="$work/gpg-status.txt"
gpg_stderr="$work/gpg-stderr.txt"
gpg_rc=0
GNUPGHOME=$gpg_tmp gpg --batch --status-file "$gpg_status" --verify "$dist_out/SHA256SUMS.asc" "$dist_out/SHA256SUMS" \
  >/dev/null 2>"$gpg_stderr" || gpg_rc=$?
if ((gpg_rc != 0)); then
  cat "$gpg_stderr" "$gpg_status" >&2 || true
  die "gpg --verify failed for SHA256SUMS.asc (exit $gpg_rc)"
fi

# L1: Reject revoked or expired keys/signatures explicitly, and require GOODSIG + pinned primary VALIDSIG.
# Use POSIX ERE `( |$)` rather than GNU `\b` so macOS BSD grep behaves identically to Linux GNU grep.
if grep -qE '^\[GNUPG:\] (REVKEYSIG|KEYREVOKED|EXPKEYSIG|EXPSIG|BADSIG|ERRSIG)( |$)' "$gpg_status"; then
  cat "$gpg_stderr" "$gpg_status" >&2 || true
  die "PGP signature on SHA256SUMS.asc rejected (revoked, expired, or bad key/signature)"
fi
grep -qE '^\[GNUPG:\] GOODSIG( |$)' "$gpg_status" || {
  cat "$gpg_stderr" "$gpg_status" >&2 || true
  die "PGP verification for SHA256SUMS.asc did not emit GOODSIG"
}
sig_primary=$(awk '$1 == "[GNUPG:]" && $2 == "VALIDSIG" { print toupper($12); exit }' "$gpg_status")
[[ -n "$sig_primary" ]] || die "PGP verification failed for SHA256SUMS.asc (missing VALIDSIG)"
[[ "$sig_primary" == "$want_fpr" ]] ||
  die "SHA256SUMS.asc signed by primary key $sig_primary, expected $want_fpr"
echo "release-attach: verified PGP signature SHA256SUMS.asc (GOODSIG + pinned primary key $sig_primary)"

# L4 / H2: Record pinned identities and SHA-256 of ALL published files (12; 9 on a candidate) in signed-manifest.json.
manifest_names=("${expected_names[@]}")
((rc)) || manifest_names+=(stable-update.json stable-update.json.asc)
python3 - "$version" "$sig_primary" "$apple_team_id" "$win_leaf_hash" "$dist_out" "$feed_out" "$out_dir/signed-manifest.json" "$win_signer_org" "$win_signer_eku" "${manifest_names[@]}" <<'PY'
import hashlib, json, sys
from pathlib import Path

version, pgp_fpr, apple_team_id, win_leaf, dist_dir, feed_dir, out_path, win_org, win_eku = sys.argv[1:10]
expected = sys.argv[10:] + ["SHA256SUMS", "SHA256SUMS.asc"]
files = {}
for name in sorted(expected):
    p = Path(dist_dir) / name
    if not p.is_file():
        p = Path(feed_dir) / name
    if not p.is_file():
        raise SystemExit(f"signed-manifest: missing {name}")
    h = hashlib.sha256()
    with p.open("rb") as f:
        for chunk in iter(lambda: f.read(1 << 16), b""):
            h.update(chunk)
    files[name] = h.hexdigest()

manifest = {
    "schema": 1,
    "version": version,
    "pgp_fpr": pgp_fpr,
    "apple_team_id": apple_team_id,
    "windows_leaf_sha256": win_leaf,
    "files": files,
}
if win_org:
    manifest["windows_signer"] = {"organization": win_org, "eku": win_eku}
Path(out_path).write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
PY

echo "release-attach: ready to publish from DIST=$dist_out FEED=$feed_out"
