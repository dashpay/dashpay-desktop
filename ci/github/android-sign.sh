#!/usr/bin/env bash
# release.yml (android-sign, in the `release-signing` environment): sign the candidate's APK with CI's candidate Android
# key. Builds nothing: zipalign and apksigner from the pinned build tools (ci/github/android-sdk.sh build-tools), and
# the runner's Java. Two steps: only `sign` has the key, and in it only zipalign and apksigner read the APK. That APK
# was built by the android job, which holds no secret, and an earlier step without the key checked it
# (android-apk-check.sh unsigned); `verify`, without the key, parses the signed result.
#
#   ci/github/android-sign.sh sign UNSIGNED_APK SIGNED_APK      (the only step that gets the four secrets)
#   ci/github/android-sign.sh verify SIGNED_APK VERSION          (no secret)
#
# The candidate key is configured when all four secrets of the environment are set, ANDROID_RC_KEYSTORE_B64 (the
# keystore, base64), ANDROID_RC_KEYSTORE_PASSWORD, ANDROID_RC_KEY_ALIAS and ANDROID_RC_KEY_PASSWORD, and the repository
# variable DW_ANDROID_RC_CERT_SHA256 pins its certificate's SHA-256 (docs/release/MOBILE-CANDIDATES.md).
# sign:
#   - none of the four secrets: signs nothing, warns, writes configured=false, exits 0;
#   - all four but no pin: signs nothing, writes configured=false, and fails with how to set the pin;
#   - some but not all four: fails (configured is not written: a broken setup, not an absent one).
#   Either way the candidate publishes without an APK and its notes say why. There is no fallback key: an APK signed
#   with another key cannot be installed over the candidates before it, and a tester who uninstalls to get it loses
#   the wallet. The keystore is written to a private temporary directory, deleted on every exit; no key or password
#   is printed or passed on a command line.
# verify: android-apk-check.sh signed, exactly one signer, and that signer's certificate SHA-256 equal to
# DW_ANDROID_RC_CERT_SHA256 (any case, colons allowed, as keytool prints it). Appends signed=true and cert_sha256=<hex>
# to $GITHUB_OUTPUT. A different key fails the job: the candidate publishes no APK rather than one testers could not
# install over the last.
set -euo pipefail

mode=${1:?usage: $0 sign UNSIGNED SIGNED | verify SIGNED VERSION}
: "${ANDROID_BUILD_TOOLS:?run ci/github/android-sdk.sh first}" "${GITHUB_OUTPUT:?}"
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
umask 077
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

pin=$(tr 'A-F' 'a-f' <<<"${DW_ANDROID_RC_CERT_SHA256:-}" | tr -d ': ')
pin_help="set the repository variable DW_ANDROID_RC_CERT_SHA256 to the candidate key's certificate SHA-256: keytool -list -v -storetype PKCS12 -keystore dashpay-mobile-rc.p12 -alias dashpay-mobile-rc | sed -n 's/^[[:space:]]*SHA256: //p' | tr -d ':' | tr 'A-F' 'a-f', then gh variable set DW_ANDROID_RC_CERT_SHA256 --repo ${GITHUB_REPOSITORY:-dashpay/dashpay-desktop} --body <that> (docs/release/MOBILE-CANDIDATES.md)"
check_pin_format() {
  if [[ -n "$pin" && ! "$pin" =~ ^[0-9a-f]{64}$ ]]; then
    echo "::error::android-sign: DW_ANDROID_RC_CERT_SHA256 is not a SHA-256 ($DW_ANDROID_RC_CERT_SHA256): $pin_help" >&2
    exit 1
  fi
}

case "$mode" in
sign)
  in=${2:?} dest=${3:?}
  set_count=0
  for v in ANDROID_RC_KEYSTORE_B64 ANDROID_RC_KEYSTORE_PASSWORD ANDROID_RC_KEY_ALIAS ANDROID_RC_KEY_PASSWORD; do
    [[ -z "${!v:-}" ]] || set_count=$((set_count + 1))
  done
  if ((set_count == 0)); then
    echo "::warning::android-sign: the candidate Android signing key is not configured (ANDROID_RC_KEYSTORE_B64, ANDROID_RC_KEYSTORE_PASSWORD, ANDROID_RC_KEY_ALIAS, ANDROID_RC_KEY_PASSWORD in the release-signing environment): this candidate publishes no APK (docs/release/MOBILE-CANDIDATES.md)"
    echo "configured=false" >>"$GITHUB_OUTPUT"
    exit 0
  fi
  ((set_count == 4)) || { echo "::error::android-sign: $set_count of the four ANDROID_RC_* secrets are set; set all four or none" >&2; exit 1; }
  check_pin_format
  if [[ -z "$pin" ]]; then
    echo "configured=false" >>"$GITHUB_OUTPUT"
    echo "::error::android-sign: the candidate key's certificate is not pinned, so this candidate publishes no APK: $pin_help" >&2
    exit 1
  fi
  printf '%s' "$ANDROID_RC_KEYSTORE_B64" | base64 -d >"$tmp/candidate.keystore" 2>/dev/null ||
    { echo "::error::android-sign: ANDROID_RC_KEYSTORE_B64 is not base64" >&2; exit 1; }
  [[ -s "$tmp/candidate.keystore" ]] || { echo "::error::android-sign: ANDROID_RC_KEYSTORE_B64 decodes to nothing" >&2; exit 1; }
  mkdir -p "$(dirname "$dest")"
  # 16 KB pages for the native library (Android 15+ devices with 16 KB pages), 4-byte alignment for the rest.
  "$ANDROID_BUILD_TOOLS/zipalign" -f -P 16 4 "$in" "$tmp/aligned.apk"
  "$ANDROID_BUILD_TOOLS/apksigner" sign --ks "$tmp/candidate.keystore" \
    --ks-key-alias "$ANDROID_RC_KEY_ALIAS" --ks-pass env:ANDROID_RC_KEYSTORE_PASSWORD --key-pass env:ANDROID_RC_KEY_PASSWORD \
    --out "$dest" "$tmp/aligned.apk"
  rm -f "$dest.idsig"
  echo "configured=true" >>"$GITHUB_OUTPUT"
  ;;
verify)
  apk=${2:?} version=${3:?}
  check_pin_format
  [[ -n "$pin" ]] || { echo "::error::android-sign: no certificate to verify against: $pin_help" >&2; exit 1; }
  "$ANDROID_BUILD_TOOLS/zipalign" -c -P 16 4 "$apk"
  "$here/android-apk-check.sh" "$apk" "$version" signed
  certs=()
  while IFS= read -r c; do certs+=("$c"); done < <(
    "$ANDROID_BUILD_TOOLS/apksigner" verify --print-certs "$apk" |
      sed -n 's/^Signer #[0-9]* certificate SHA-256 digest: \([0-9a-f]\{64\}\)$/\1/p')
  ((${#certs[@]} == 1)) || { echo "::error::android-sign: expected one signer, found ${#certs[@]}" >&2; exit 1; }
  cert=${certs[0]}
  if [[ "$cert" != "$pin" ]]; then
    echo "::error::android-sign: the key's certificate SHA-256 is $cert, but DW_ANDROID_RC_CERT_SHA256 pins $pin: testers could not install this APK over the last one. Restore the candidate key from its backup; to change it on purpose, see docs/release/MOBILE-CANDIDATES.md" >&2
    exit 1
  fi
  echo "::notice::android-sign: $(basename "$apk") signed; certificate SHA-256 $cert (the pinned candidate key)"
  {
    echo "signed=true"
    echo "cert_sha256=$cert"
  } >>"$GITHUB_OUTPUT"
  ;;
*) echo "usage: $0 sign UNSIGNED SIGNED | verify SIGNED VERSION" >&2; exit 2 ;;
esac
