#!/usr/bin/env bash
# Test of ci/github/android-sign.sh (and the parts of android-apk-check.sh it runs) with stub build tools: zipalign,
# apksigner and aapt2 stand-ins that copy, record their arguments and print what the test chooses. Checks each outcome,
# $GITHUB_OUTPUT, that no secret reaches the output or a command line, and that the keystore is gone after every run.
#
#   ci/github/android-sign-test.sh
# shellcheck disable=SC2016,SC2034,SC2329 # check() takes expressions as strings
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fail=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fail=1; fi; }

bt=$work/bt
mkdir -p "$bt" "$work/tmp"
version=1.0.0-rc.4
cert_a=$(printf '%064x' 10)
cert_b=$(printf '%064x' 11)
cat >"$bt/zipalign" <<'EOF'
#!/usr/bin/env bash
echo "zipalign $*" >>"$STUB_LOG"
if [[ "$1" == -c ]]; then exit 0; fi
in=${*: -2:1} out=${*: -1}
cp "$in" "$out"
EOF
cat >"$bt/apksigner" <<'EOF'
#!/usr/bin/env bash
echo "apksigner $*" >>"$STUB_LOG"
case "$1" in
sign)
  args=("$@"); ks= out=
  for ((i = 0; i < ${#args[@]}; i++)); do
    case "${args[i]}" in --ks) ks=${args[i+1]} ;; --out) out=${args[i+1]} ;; esac
  done
  [[ -s "$ks" ]] || { echo "no keystore at $ks" >&2; exit 1; }
  echo "$ks" >>"$STUB_KS"
  cp "${args[-1]}" "$out"
  touch "$out.stub-signed"
  ;;
verify)
  [[ -e "${*: -1}.stub-signed" ]] || { echo "DOES NOT VERIFY"; exit 1; }
  # As the real one does with this APK's minSdk 29: v2 is looked at only for an Android below 9 (API 28).
  v2=false
  [[ " $* " == *" --min-sdk-version 24 "* ]] && v2=${STUB_V2:-true}
  echo "Verifies"
  echo "Verified using v2 scheme (APK Signature Scheme v2): $v2"
  echo "Verified using v3 scheme (APK Signature Scheme v3): true"
  n=0
  for c in $STUB_CERTS; do n=$((n + 1)); echo "Signer #$n certificate SHA-256 digest: $c"; done
  ;;
esac
EOF
cat >"$bt/aapt2" <<EOF
#!/usr/bin/env bash
echo "package: name='org.dash.wallet.mobile' versionCode='$("$here/mobile-version.sh" code "$version")' versionName='$version' platformBuildVersionName='16'"
echo "minSdkVersion:'29'"
echo "targetSdkVersion:'36'"
echo "native-code: 'arm64-v8a'"
EOF
chmod +x "$bt"/*
python3 -I - "$work" "$version" <<'PY'
import os, struct, sys, zipfile

work, version = sys.argv[1], sys.argv[2].encode()

def make_elf64(phdrs_spec, payload=b""):
    ehdr = bytearray(64)
    ehdr[0:6] = b"\x7fELF\x02\x01"
    struct.pack_into("<Q", ehdr, 32, 64)
    struct.pack_into("<HH", ehdr, 54, 56, len(phdrs_spec))
    phdrs = b"".join(
        struct.pack("<IIQQQQQQ", p_type, 5, off, vaddr, vaddr, 64, 64, align)
        for p_type, off, vaddr, align in phdrs_spec
    )
    return bytes(ehdr) + phdrs + payload

good_main = make_elf64(
    [(1, 0, 0, 0x4000), (1, 0x7330, 0xB330, 0x4000), (1, 0x10000, 0x20000, 0x10000), (2, 0x100, 0x100, 8)],
    b"version " + version + b"\n",
)
cases = {
    "unsigned.apk": {"lib/arm64-v8a/libdw_app.so": good_main},
    "elf-4k.apk": {"lib/arm64-v8a/libdw_app.so": make_elf64([(1, 0, 0, 0x1000)], version)},
    "elf-non-pow2.apk": {"lib/arm64-v8a/libdw_app.so": make_elf64([(1, 0, 0, 0xC000)], version)},
    "elf-incongruent.apk": {"lib/arm64-v8a/libdw_app.so": make_elf64([(1, 0x1000, 0x2000, 0x4000)], version)},
    "elf-third-party-4k.apk": {
        "lib/arm64-v8a/libdw_app.so": good_main,
        "lib/arm64-v8a/libother.so": make_elf64([(1, 0, 0, 0x1000)]),
    },
    "elf-corrupt.apk": {
        "lib/arm64-v8a/libdw_app.so": good_main,
        "lib/arm64-v8a/libother.so": b"not-an-elf",
    },
}
for name, files in cases.items():
    with zipfile.ZipFile(os.path.join(work, name), "w") as z:
        z.writestr("AndroidManifest.xml", b"<manifest/>")
        for path, data in files.items():
            z.writestr(path, data)
PY

secret_pw=correct-horse-battery-staple-$$
ks_b64=$(printf 'a keystore' | base64)
export ANDROID_BUILD_TOOLS=$bt STUB_LOG=$work/stub.log STUB_KS=$work/stub.ks TMPDIR=$work/tmp GITHUB_REPOSITORY=o/r
# run <mode> <args...>: android-sign.sh with a fresh GITHUB_OUTPUT; sets $status, $out (GITHUB_OUTPUT) and $log
run() {
  : >"$STUB_LOG"; : >"$STUB_KS"; : >"$work/output"; status=0
  GITHUB_OUTPUT=$work/output "$here/android-sign.sh" "$@" >"$work/log" 2>&1 || status=$?
  out=$(cat "$work/output"); log=$(cat "$work/log")
}
keys=(ANDROID_RC_KEYSTORE_B64="$ks_b64" ANDROID_RC_KEYSTORE_PASSWORD="$secret_pw" ANDROID_RC_KEY_ALIAS=rc ANDROID_RC_KEY_PASSWORD="$secret_pw")
no_tmp_left() { [[ -z "$(ls -A "$work/tmp")" ]]; }
no_secret_out() { ! grep -rqF "$secret_pw" "$work/log" "$STUB_LOG" && ! grep -qF "$ks_b64" "$work/log"; }

dest=$work/signed-no-secrets.apk
run sign "$work/unsigned.apk" "$dest"
check "no secrets: signs nothing, configured=false, exit 0, a warning" \
  '[[ $status -eq 0 && $out == configured=false && ! -e $dest ]] && grep -qF "::warning::" <<<"$log" && no_tmp_left'
rm -f "$dest" "$dest.stub-signed"

dest=$work/signed-no-secrets-bad-pin.apk
DW_ANDROID_RC_CERT_SHA256=nothex run sign "$work/unsigned.apk" "$dest"
check "no secrets with a malformed pin: secrets checked first, configured=false, exit 0" \
  '[[ $status -eq 0 && $out == configured=false && ! -e $dest ]] && grep -qF "is not configured" <<<"$log" && no_tmp_left'
rm -f "$dest" "$dest.stub-signed"

for n in 1 2 3; do
  dest=$work/signed-partial-$n.apk
  status=0; : >"$STUB_LOG"; : >"$STUB_KS"; : >"$work/output"
  env "${keys[@]:0:n}" DW_ANDROID_RC_CERT_SHA256="$cert_a" GITHUB_OUTPUT="$work/output" \
    "$here/android-sign.sh" sign "$work/unsigned.apk" "$dest" >"$work/log" 2>&1 || status=$?
  out=$(cat "$work/output"); log=$(cat "$work/log")
  check "$n of four secrets: fails, configured not written, nothing signed, no keystore left" \
    '[[ $status -ne 0 && -z $out && ! -e $dest ]] && grep -qF "of the four ANDROID_RC_* secrets are set" <<<"$log" && no_tmp_left && no_secret_out'
  rm -f "$dest" "$dest.stub-signed"
done

dest=$work/signed-no-pin.apk
status=0; : >"$STUB_LOG"; : >"$STUB_KS"; : >"$work/output"
env "${keys[@]}" GITHUB_OUTPUT="$work/output" "$here/android-sign.sh" sign "$work/unsigned.apk" "$dest" >"$work/log" 2>&1 || status=$?
out=$(cat "$work/output"); log=$(cat "$work/log")
check "all four secrets, no certificate pin: fails, configured=false, nothing signed, says how to set the pin" \
  '[[ $status -ne 0 && $out == configured=false && ! -e $dest ]] && grep -qF "gh variable set DW_ANDROID_RC_CERT_SHA256" <<<"$log" && ! grep -q "^apksigner sign" "$STUB_LOG" && no_tmp_left && no_secret_out'
rm -f "$dest" "$dest.stub-signed"

dest=$work/signed-bad-pin.apk
status=0; : >"$STUB_LOG"; : >"$STUB_KS"; : >"$work/output"
env "${keys[@]}" DW_ANDROID_RC_CERT_SHA256=nothex GITHUB_OUTPUT="$work/output" "$here/android-sign.sh" sign "$work/unsigned.apk" "$dest" >"$work/log" 2>&1 || status=$?
log=$(cat "$work/log")
check "a pin that is not a SHA-256: fails before signing with a pin-format error" \
  '[[ $status -ne 0 && ! -e $dest ]] && grep -qF "DW_ANDROID_RC_CERT_SHA256 is not a SHA-256" <<<"$log" && no_tmp_left'
rm -f "$dest" "$dest.stub-signed"

dest=$work/signed-bad-b64.apk
status=0; : >"$STUB_LOG"; : >"$STUB_KS"; : >"$work/output"
env "${keys[@]/#ANDROID_RC_KEYSTORE_B64=*/ANDROID_RC_KEYSTORE_B64=@@@not base64@@@}" DW_ANDROID_RC_CERT_SHA256="$cert_a" GITHUB_OUTPUT="$work/output" \
  "$here/android-sign.sh" sign "$work/unsigned.apk" "$dest" >"$work/log" 2>&1 || status=$?
log=$(cat "$work/log")
check "a keystore secret that is not base64: fails, nothing signed, no keystore left" \
  '[[ $status -ne 0 && ! -e $dest ]] && grep -qF "is not base64" <<<"$log" && no_tmp_left && no_secret_out'
rm -f "$dest" "$dest.stub-signed"

dest=$work/signed-ok.apk
status=0; : >"$STUB_LOG"; : >"$STUB_KS"; : >"$work/output"
env "${keys[@]}" DW_ANDROID_RC_CERT_SHA256="$cert_a" GITHUB_OUTPUT="$work/output" "$here/android-sign.sh" sign "$work/unsigned.apk" "$dest" >"$work/log" 2>&1 || status=$?
out=$(cat "$work/output"); log=$(cat "$work/log")
check "all four and the pin: aligns and signs, configured=true, the keystore existed while signing and is gone now" \
  '[[ $status -eq 0 && $out == configured=true && -s $dest ]] && grep -q "^zipalign -f -P 16 4 " "$STUB_LOG" && [[ -s $STUB_KS && ! -e $(cat "$STUB_KS") ]] && no_tmp_left'
check "the passwords reach apksigner only through the environment, never its command line or the log" \
  'grep -qF -- "--ks-pass env:ANDROID_RC_KEYSTORE_PASSWORD --key-pass env:ANDROID_RC_KEY_PASSWORD" "$STUB_LOG" && no_secret_out'

STUB_CERTS=$cert_a DW_ANDROID_RC_CERT_SHA256=$cert_a run verify "$dest" "$version"
check "verify: the pinned certificate: signed=true and its SHA-256" \
  '[[ $status -eq 0 ]] && grep -qx "signed=true" <<<"$out" && grep -qx "cert_sha256=$cert_a" <<<"$out" && no_tmp_left'
colon=$(sed 's/../&:/g;s/:$//' <<<"$cert_a" | tr a-f A-F)
STUB_CERTS=$cert_a DW_ANDROID_RC_CERT_SHA256=$colon run verify "$dest" "$version"
check "verify: the pin as keytool prints it (upper case, colons) is the same pin" '[[ $status -eq 0 ]] && grep -qx "cert_sha256=$cert_a" <<<"$out"'
STUB_CERTS=$cert_b DW_ANDROID_RC_CERT_SHA256=$cert_a run verify "$dest" "$version"
check "verify: another key's certificate: refused, nothing written" \
  '[[ $status -ne 0 && -z $out ]] && grep -qF "but DW_ANDROID_RC_CERT_SHA256 pins $cert_a" <<<"$log" && no_tmp_left'
STUB_CERTS="$cert_a $cert_b" DW_ANDROID_RC_CERT_SHA256=$cert_a run verify "$dest" "$version"
check "verify: more than one signer: refused" '[[ $status -ne 0 && -z $out ]] && grep -qF "expected one signer, found 2" <<<"$log"'
STUB_CERTS=$cert_a run verify "$dest" "$version"
check "verify: no pin: refused" '[[ $status -ne 0 && -z $out ]] && grep -qF "no certificate to verify against" <<<"$log"'
STUB_CERTS=$cert_a DW_ANDROID_RC_CERT_SHA256=$cert_a run verify "$work/unsigned.apk" "$version"
check "verify: an unsigned APK: refused" '[[ $status -ne 0 && -z $out ]]'
STUB_V2=false STUB_CERTS=$cert_a DW_ANDROID_RC_CERT_SHA256=$cert_a run verify "$dest" "$version"
check "verify: an APK signed with v3 alone: refused" \
  '[[ $status -ne 0 && -z $out ]] && grep -qF "not signed with APK Signature Scheme v2" <<<"$log"'
STUB_CERTS=$cert_a DW_ANDROID_RC_CERT_SHA256=$cert_a run verify "$dest" 1.0.0-rc.5
check "verify: an APK of another version: refused" '[[ $status -ne 0 && -z $out ]]'
rm -f "$dest" "$dest.stub-signed"

# android-apk-check.sh ELF 16 KB PT_LOAD alignment checks.
apk_check() {
  status=0
  "$here/android-apk-check.sh" "$1" "$version" unsigned >"$work/log" 2>&1 || status=$?
  log=$(cat "$work/log")
}

apk_check "$work/unsigned.apk"
check "apk-check: 16 KB ELF-aligned unsigned APK passes" '[[ $status -eq 0 ]] && grep -qF "16 KB ELF-aligned" <<<"$log"'
apk_check "$work/elf-4k.apk"
check "apk-check: 4 KB PT_LOAD alignment refused" '[[ $status -ne 0 ]] && grep -qF "alignment is 0x1000" <<<"$log"'
apk_check "$work/elf-non-pow2.apk"
check "apk-check: non-power-of-two PT_LOAD alignment refused" '[[ $status -ne 0 ]] && grep -qF "alignment is 0xc000" <<<"$log"'
apk_check "$work/elf-incongruent.apk"
check "apk-check: offset/vaddr not congruent mod 16 KB refused" '[[ $status -ne 0 ]] && grep -qF "not congruent mod 0x4000" <<<"$log"'
apk_check "$work/elf-third-party-4k.apk"
check "apk-check: 4 KB third-party .so refused" '[[ $status -ne 0 ]] && grep -qF "libother.so PT_LOAD #1 alignment is 0x1000" <<<"$log"'
apk_check "$work/elf-corrupt.apk"
check "apk-check: non-ELF .so refused" '[[ $status -ne 0 ]] && grep -qF "libother.so is not a 64-bit little-endian ELF" <<<"$log"'

exit $fail
