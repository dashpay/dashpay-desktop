#!/usr/bin/env bash
# The scripts that let a stable version be tested before it is signed and published: pe-signature.py, build-files.sh,
# signed-files.sh, app-test-inputs.sh with the titles of the three app-test workflows, and ci/update-test/. Against
# fake-github.py and the small build of build-fixture.py. No network, and nothing on this machine is changed. The groups of cases
# run side by side; name one or more to run only those.
#
#   ci/release/signed-files-test.sh [pe | build | build_runs | signed | signed_runs | inputs | downloads | stand_in]...
# shellcheck disable=SC2016,SC2034,SC2100,SC2329 # check() takes expressions as strings
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
base=$(mktemp -d)
work=$base
trap 'rm -rf "$base"' EXIT
fail=0
check() {
  if eval "$2"; then echo "ok   $1"; else
    echo "FAIL $1"
    sed 's/^/     | /' "$work/out" | tail -n 25
    fail=1
  fi
}
run() { rc=0; "$@" > "$work/out" 2>&1 || rc=$?; }
refused() { [[ $rc -ne 0 ]] && grep -qF -- "$1" "$work/out"; }
export DW_RETRY_SECONDS=0 GH_TOKEN=x
mkdir "$base/bin"
cp "$root/ci/release/fake-github.py" "$base/bin/gh"
export PATH="$base/bin:$PATH" WORKFLOWS=$root/.github/workflows
sum() { python3 -I -c 'import hashlib, sys; print(hashlib.sha256(open(sys.argv[1], "rb").read()).hexdigest())' "$1"; }

# --- a repository whose pinned release key is this test's
mkdir -m 700 "$base/gnupg" "$base/other"
key() { gpg --homedir "$1" --batch --quiet --passphrase '' --quick-generate-key "$2" ed25519 sign never 2> /dev/null; }
key "$base/gnupg" release@example.invalid
key "$base/other" other@example.invalid
fingerprint=$(gpg --homedir "$base/gnupg" --batch --with-colons --list-keys 2> /dev/null | awk -F: '$1 == "fpr" {print $10; exit}')
git init -q -b main "$base/repo"
cd "$base/repo"
git config user.name t
git config user.email t@example.invalid
mkdir -p ci docs/release
cp -R "$root/ci/release" "$root/ci/github" ci/
gpg --homedir "$base/gnupg" --batch --armor --export > docs/release/release-key.asc
echo "{\"pgp_fingerprint\": \"$fingerprint\"}" > docs/release/signing-identities.json
git add . && git commit -q -m one
sha=$(git rev-parse HEAD)
git update-ref refs/tags/v1.0.1 "$sha"
git update-ref refs/tags/v1.0.2-rc.1 "$sha"
beside=$(git commit-tree -m beside 'HEAD^{tree}')
prefix=dashpay-desktop-1.0.1
b=$base/b
python3 -I ci/release/build-fixture.py "$b" 1.0.1 1021 "$base/gnupg"
sums=$(sum "$b/release/SHA256SUMS") manifest=$(sum "$b/manifest")
exe=$b/release/$prefix-windows-x64-setup.exe
unsigned=$(sum "$b/dist-windows/$prefix-windows-x64-setup.exe")
sed "s/^[0-9a-f]*\(  .*setup\.exe\)\$/$unsigned\1/" "$b/release/SHA256SUMS" | LC_ALL=C sort -k2 > "$base/want"
want=$(sum "$base/want")

pe() {
  strip() { run python3 -I ci/release/pe-signature.py strip "$1"; }
  edit() { # edit CODE: a copy of the signed installer, changed by Python code on `d`; `end` is where the certificate table starts
    python3 -I - "$exe" "$work/edited.exe" "$1" "$PWD/ci/release/pe-signature.py" <<'PY'
import importlib.util, struct, sys
sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location("pe", sys.argv[4])
pe = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pe)
d = bytearray(open(sys.argv[1], "rb").read())
at, entry = pe.header(d)
end, size = struct.unpack_from("<II", d, entry)
fix = True
exec(sys.argv[3])
if fix:
    struct.pack_into("<I", d, at, pe.checksum(d, at))
open(sys.argv[2], "wb").write(d)
PY
    strip "$work/edited.exe"
  }
  strip "$exe"
  check "strip: finds the unsigned installer, and offers one checksum for each possible padding" '[[ $rc -eq 0 && $(wc -l < "$work/out") -eq 4 ]] && grep -qx "$unsigned" "$work/out"'
  edit 'd[0x210] ^= 1'
  check "strip: a changed byte of the program is another file" '[[ $rc -eq 0 ]] && ! grep -qx "$unsigned" "$work/out"'
  edit 'd[0x90] ^= 1'
  check "strip: so is a changed header" '[[ $rc -eq 0 ]] && ! grep -qx "$unsigned" "$work/out"'
  edit 'd[end - 1] = 7'
  check "strip: so is a padding that is not zero" '[[ $rc -eq 0 ]] && ! grep -qx "$unsigned" "$work/out"'
  edit 'd += b"\0" * 8'
  check "strip: refuses something behind the certificate table" 'refused "does not end the file"'
  edit 'd += b"evil" * 2; struct.pack_into("<I", d, entry + 4, size + 8); struct.pack_into("<I", d, end, size + 8)'
  check "strip: refuses something behind the signature in the table" 'refused "something follows the signature"'
  edit 'd += b"\0" * 8; struct.pack_into("<I", d, entry + 4, size + 8); struct.pack_into("<I", d, end, size + 8)'
  check "strip: refuses more zero bytes there than padding needs" 'refused "something follows the signature"'
  edit 'd += d[end:]; struct.pack_into("<I", d, entry + 4, size * 2)'
  check "strip: refuses a second certificate" 'refused "something else than one Authenticode signature"'
  edit 'struct.pack_into("<H", d, end + 6, 1)'
  check "strip: refuses another kind of certificate" 'refused "something else than one Authenticode signature"'
  edit 'd[end + 8] = 0x31'
  check "strip: refuses a signature that is not PKCS #7" 'refused "is not PKCS #7"'
  edit 'fix = False; d[at] ^= 1'
  check "strip: refuses a wrong checksum" 'refused "checksum is wrong"'
  strip "$b/dist-windows/$prefix-windows-x64-setup.exe"
  check "strip: refuses a file without a signature" 'refused "carries no signature"'
  echo x > "$work/text"; strip "$work/text"
  check "strip: refuses what is no program" 'refused "not a Windows program"'
  edit 'fix = False; d[0x80] = 0x51'
  check "strip: nor one without a PE header" 'refused "not a Windows program"'
  edit 'fix = False; struct.pack_into("<H", d, 0x98, 0x107)'
  check "strip: refuses an unknown kind of optional header" 'refused "an optional header without a certificate table entry"'
  edit 'fix = False; struct.pack_into("<I", d, 0x98 + 92, 4)'
  check "strip: refuses a header that has no entry for the certificate table" 'refused "an optional header without a certificate table entry"'
  edit 'd[end + 9] = 0x85'
  check "strip: refuses a signature whose length cannot be read" 'refused "is not PKCS #7"'
  local length
  for length in 1016 1017 1023 1024; do
    python3 -I ci/release/build-fixture.py "$work/l$length" 1.0.1 "$length"; strip "$work/l$length/release/$prefix-windows-x64-setup.exe"
    check "strip: an installer of $length bytes" '[[ $rc -eq 0 ]] && grep -qx "$(sum "$work/l$length/dist-windows/$prefix-windows-x64-setup.exe")" "$work/out"'
  done
  run python3 -I ci/release/pe-signature.py attach "$b/dist-windows/$prefix-windows-x64-setup.exe" "$work/text" "$work/never"
  check "attach: refuses what is no detached signature" 'refused "is not one PKCS7 block" && [[ ! -e "$work/never" ]]'
  python3 -I -c 'import base64; print("-----BEGIN PKCS7-----\n%s\n-----END PKCS7-----" % base64.b64encode(b"0\x02ab").decode())' > "$work/good.pem"
  python3 -I -c 'import base64; print("-----BEGIN PKCS7-----\n%s\n-----END PKCS7-----" % base64.b64encode(b"0\x02abevil").decode())' > "$work/more.pem"
  run python3 -I ci/release/pe-signature.py attach "$b/dist-windows/$prefix-windows-x64-setup.exe" "$work/more.pem" "$work/never"
  check "attach: refuses something behind the signature" 'refused "something follows the detached signature" && [[ ! -e "$work/never" ]]'
  run python3 -I ci/release/pe-signature.py attach "$exe" "$work/good.pem" "$work/never"
  check "attach: refuses a file that is signed already" 'refused "carries a signature already" && [[ ! -e "$work/never" ]]'
}

# --- GitHub: the build 50, a candidate's build 70, the signing run 60
run_json() { jq -n --argjson id "$1" --arg e "$2" --arg b "$3" --arg s "$4" --arg t "$5" '{id: $id, event: $e, head_branch: $b, head_sha: $s, display_title: $t, status: "completed", conclusion: "success", run_attempt: 1, created_at: "2026-01-04T00:00:00Z"}'; }
signing_title="Sign v1.0.1 at $sha for a pre-release, build 50, Windows signature Azure Artifact Signing"
fresh() {
  export FAKE=$work/gh
  local a=$FAKE/artifacts f
  rm -rf "$FAKE" "$work/got" && mkdir -p "$a/50" "$a/60" "$a/70/release-v1.0.2-rc.1"
  cp -R "$b/unsigned" "$a/50/unsigned-signing-inputs-v1.0.1"
  cp -R "$b/macos" "$a/50/macos-signed-v1.0.1"
  cp -R "$b/dist-linux" "$b/dist-windows" "$a/50/"
  cp -R "$b/signed" "$a/60/stable-signed-v1.0.1"
  (cd "$a/70/release-v1.0.2-rc.1" && for f in linux-amd64.deb linux-x86_64.AppImage macos-universal.dmg windows-x64-setup.exe; do
    f=dashpay-desktop-1.0.2-rc.1-$f; echo "$f" > "$f"; echo "$(sum "$f")  $f"; done > SHA256SUMS)
  : > "$FAKE/attested"
  {
    for f in "$a/50/unsigned-signing-inputs-v1.0.1/unsigned.SHA256SUMS" "$a/50/macos-signed-v1.0.1"/*; do echo "$(sum "$f") release.yml refs/tags/v1.0.1 $sha"; done
    echo "$(sum "$a/70/release-v1.0.2-rc.1/SHA256SUMS") release.yml refs/tags/v1.0.2-rc.1 $sha"
  } > "$FAKE/attested-by"
  jq -n --argjson b "$(run_json 50 push v1.0.1 "$sha" x)" --argjson c "$(run_json 70 push v1.0.2-rc.1 "$sha" x)" \
    --argjson s "$(run_json 60 workflow_dispatch main "$sha" "$signing_title")" \
    '{next: 100, releases: [], runs: {"release.yml": [$b, $c], "release-sign-stable.yml": [$s]}}' > "$FAKE/state.json"
}
set_state() { jq "$1" "$FAKE/state.json" > "$FAKE/s" && mv "$FAKE/s" "$FAKE/state.json"; }
# arguments SCRIPT GOOD... -- NAME=VALUE...: with each NAME=VALUE instead of the good --NAME the script says what is wrong with it, before it asks GitHub.
arguments() {
  local script=$1 good=() bad
  shift
  while [[ "$1" != -- ]]; do good+=("$1"); shift; done
  shift
  for bad in "$@"; do
    fresh; FAIL_READ=repos run "ci/release/$script.sh" "${good[@]}" "--${bad%%=*}" "${bad#*=}"
    check "$script: refuses --${bad%%=*} ${bad#*=}" 'refused "--${bad%%=*} must" && ! grep -q "HTTP 502" "$work/out" && nothing'
  done
}
nothing() { [[ -z "$(ls -A "$work/got" 2> /dev/null)" ]]; }

files() { run ci/release/build-files.sh --tag v1.0.1 --sha "$sha" --run-id 50 --repo o/r --out "$work/got" "$@"; }
build_runs() {
  local c f
  for c in ".head_sha = \"$beside\"" '.event = "workflow_dispatch"' '.head_branch = "main"' '.conclusion = "failure"' '.status = "in_progress"' '.from = "x/r"'; do
    fresh; set_state "(.runs[\"release.yml\"][0]) |= ($c)"; files
    check "build-files: refuses a run with ${c:0:30}" 'refused "is not a green build of v1.0.1" && nothing'
  done
  fresh; set_state '.runs["ci.yml"] = [.runs["release.yml"][0]] | .runs["release.yml"] = []'; files
  check "build-files: refuses a run of another workflow" 'refused "is not a green build of v1.0.1" && nothing'
  for f in unsigned-signing-inputs-v1.0.1/unsigned.SHA256SUMS "macos-signed-v1.0.1/$prefix-macos-ci-signed.tar"; do
    for c in d 's/release\.yml/ci.yml/' 's,refs/tags/v1.0.1,refs/heads/main,' "s/ $sha/ $beside/"; do
      fresh; sed -i.bak "/^$(sum "$FAKE/artifacts/50/$f")/$c" "$FAKE/attested-by"; files
      check "build-files: refuses ${f##*/} without this build's attestation (${c:0:24})" 'refused "${f##*/} has no attestation" && nothing'
    done
  done
}
build() {
  local s f file
  ln -s "$work" "$work/link"
  arguments build-files --tag v1.0.1 --sha "$sha" --run-id 50 --repo o/r --out "$work/got" -- tag=1.0.1 "tag=v1.0.1 x" sha=main run-id=50x repo=o files="${sums}a" system=ios out="$work/link"
  fresh; FAIL_READ=actions/runs/50 files
  check "build-files: refuses a run that cannot be read" 'refused "cannot read run 50" && nothing'
  fresh; files
  check "build-files: the checksum over the files of the release, with the unsigned installer" '[[ $rc -eq 0 && "$(tail -n 1 "$work/out")" == "$want" ]] && cmp -s "$work/got/BUILD-FILES" "$base/want"'
  for s in macos:macos-universal.dmg windows:windows-x64-setup.exe linux:linux-amd64.deb linux:linux-x86_64.AppImage; do
    file=$prefix-${s#*:}
    fresh; files --system "${s%:*}" --files "$want"
    check "build-files: gives ${s%:*} its file, ${s#*:}" '[[ $rc -eq 0 && -s "$work/got/$file" ]] && grep -qx "$(sum "$work/got/$file")  $file" "$base/want"'
  done
  fresh; files --files "$sums"
  check "build-files: refuses files with another checksum than the title names" 'refused "have the checksum $want, not $sums" && nothing'
  for s in "windows:dist-windows/$prefix-windows-x64-setup.exe" "linux:dist-linux/$prefix-linux-x86_64.AppImage"; do
    fresh; echo x >> "$FAKE/artifacts/50/${s#*:}"; files --system "${s%:*}"
    check "build-files: refuses another ${s##*/} than the list names" 'refused "has another checksum than BUILD-FILES lists" && nothing'
  done
  fresh; f=$FAKE/artifacts/50/dist-windows/$prefix-windows-x64-setup.exe; mv "$f" "$FAKE/real"; ln -s "$FAKE/real" "$f"; files --system windows
  check "build-files: refuses a link" 'refused "there is no regular file" && nothing'
  fresh; f=$FAKE/artifacts/50/unsigned-signing-inputs-v1.0.1/unsigned.SHA256SUMS; grep -v AppImage "$f" > "$FAKE/x"; mv "$FAKE/x" "$f"; sum "$f" > "$FAKE/attested"; files
  check "build-files: refuses a build without one of the files" 'refused "does not list $prefix-linux-x86_64.AppImage exactly once" && nothing'
  fresh; f=$FAKE/artifacts/50/macos-signed-v1.0.1/$prefix-macos-ci-signed.tar; echo x > "$work/x"; tar -cf "$f" -C "$work" x; sum "$f" > "$FAKE/attested"; files
  check "build-files: or without the macOS app" 'refused "has no dist/$prefix-macos-universal.dmg" && nothing'
  fresh; mkdir "$work/got"; echo x > "$work/got/x"; files
  check "build-files: writes only into an empty directory" 'refused "is not empty"'
  fresh; run ci/release/build-files.sh --tag v1.0.2-rc.1 --sha "$sha" --run-id 70 --repo o/r --out "$work/got" --system windows
  check "build-files: a candidate's list is its SHA256SUMS" '[[ $rc -eq 0 && -s "$work/got/dashpay-desktop-1.0.2-rc.1-windows-x64-setup.exe" ]] && cmp -s "$work/got/BUILD-FILES" <(LC_ALL=C sort -k2 "$FAKE/artifacts/70/release-v1.0.2-rc.1/SHA256SUMS")'
  fresh; : > "$FAKE/attested-by"; run ci/release/build-files.sh --tag v1.0.2-rc.1 --sha "$sha" --run-id 70 --repo o/r --out "$work/got" --system windows
  check "build-files: which needs its attestation too" 'refused "SHA256SUMS has no attestation" && nothing'
}

get_signed() { run ci/release/signed-files.sh --tag v1.0.1 --repo o/r --out "$work/got" "$@"; }
resign() { # resign FILE: the signing run's signatures with FILE replaced by $work/new
  mkdir "$work/u" && python3 -I ci/github/unpack-signatures.py "$FAKE/artifacts/60/stable-signed-v1.0.1/signatures.tar" "$work/u" > /dev/null
  cp "$work/new" "$work/u/sigs/$1" && tar -cf "$FAKE/artifacts/60/stable-signed-v1.0.1/signatures.tar" -C "$work/u" sigs && rm -rf "$work/u"
}
signed() {
  local s f id
  ln -s "$work" "$work/link"
  arguments signed-files --tag v1.0.1 --repo o/r --signing 60 --sums "$sums" --out "$work/got" -- tag=v1.0.2-rc.1 repo=o signing=60x sums="${sums}a" manifest=x system=ios out="$work/link"
  fresh; mkdir "$work/got"; echo x > "$work/got/x"; get_signed --signing 60
  check "signed-files: writes only into an empty directory" 'refused "is not empty"'
  for s in macos:macos-universal.app.tar.gz windows:windows-x64-setup.exe linux:linux-x86_64.AppImage; do
    f=$prefix-${s#*:}
    fresh; get_signed --signing 60 --sums "$sums" --manifest "$manifest" --system "${s%:*}"
    check "signed-files: puts together what a copy on ${s%:*} downloads, as it is published later" '[[ $rc -eq 0 && $(ls "$work/got" | wc -l) -eq 5 ]] && cmp -s "$work/got/$f" "$b/release/$f" && cmp -s "$work/got/stable-update.json" "$b/manifest"'
    [[ "$s" != windows:* ]] || check "signed-files: on Windows it says that the PGP signature was not checked" 'grep -q "NOT CHECKED here: the PGP signature" "$work/out"'
  done
  fresh; get_signed --signing 60
  check "signed-files: without a system, only the lists and signatures" '[[ $rc -eq 0 && $(ls "$work/got" | wc -l) -eq 4 && $(sum "$work/got/SHA256SUMS") == "$sums" ]]'
  fresh; get_signed --signing 60 --sums "$want" --system linux
  check "signed-files: refuses another SHA256SUMS than the title names" 'refused "SHA256SUMS of v1.0.1 is $sums, not $want" && nothing'
  fresh; get_signed --signing 60 --manifest "$want" --system linux
  check "signed-files: refuses another update manifest than the title names" 'refused "stable-update.json of v1.0.1 is $manifest, not $want" && nothing'
  fresh; get_signed --signing 60 --system linux
  check "signed-files: gives no file that nothing names" 'refused "--system needs --sums or --manifest" && nothing'
  fresh; get_signed --signing 60 --manifest "$manifest" --system windows
  check "signed-files: on Windows, where no PGP signature is checked, SHA256SUMS must be named" 'refused "--system windows needs --sums" && nothing'
  fresh; echo x >> "$FAKE/artifacts/50/dist-linux/$prefix-linux-x86_64.AppImage"; get_signed --signing 60 --sums "$sums" --system linux
  check "signed-files: refuses an AppImage that SHA256SUMS does not list" 'refused "has another checksum than SHA256SUMS lists" && nothing'
  fresh; echo x >> "$FAKE/artifacts/50/dist-windows/$prefix-windows-x64-setup.exe"; get_signed --signing 60 --sums "$sums" --system windows
  check "signed-files: refuses an installer that is not the listed one with its signature" 'refused "has another checksum than SHA256SUMS lists" && nothing'
  fresh; id=900
  for f in SHA256SUMS SHA256SUMS.asc "$prefix-linux-x86_64.AppImage" "$prefix-windows-x64-setup.exe"; do cp "$b/release/$f" "$FAKE/asset-$id"; id=$((id + 1)); done
  cp "$b/manifest" "$FAKE/asset-904"; echo signature > "$FAKE/asset-905"
  set_state ".releases = [{id: 2, tag_name: \"v1.0.1\", draft: false, prerelease: true, assets: ([\"SHA256SUMS\", \"SHA256SUMS.asc\", \"$prefix-linux-x86_64.AppImage\", \"$prefix-windows-x64-setup.exe\", \"stable-update.json\", \"stable-update.json.asc\"] | to_entries | map({id: (900 + .key), name: .value}))}]"
  get_signed --manifest "$manifest" --system linux
  check "signed-files: takes published files too" '[[ $rc -eq 0 ]] && cmp -s "$work/got/$prefix-linux-x86_64.AppImage" "$b/release/$prefix-linux-x86_64.AppImage"'
  rm -rf "$work/got"; echo x >> "$FAKE/asset-903"; get_signed --sums "$sums" --system windows
  check "signed-files: and refuses one that SHA256SUMS does not list" 'refused "has another checksum than SHA256SUMS lists" && nothing'
}

signed_runs() {
  local c
  for c in "commits/v1.0.1|cannot read the commit of v1.0.1" "actions/runs/60|cannot read run 60" "compare/main|cannot tell whether run 60 ran on main"; do
    fresh; FAIL_READ=${c%|*} get_signed --signing 60 --sums "$sums" --system linux
    check "signed-files: ${c#*|}" 'refused "${c#*|}" && nothing'
  done
  fresh; get_signed --manifest "$manifest" --system linux
  check "signed-files: refuses a release that cannot be downloaded" 'refused "cannot download the files of the release v1.0.1" && nothing'
  fresh; echo '{"pgp_fingerprint": ".*"}' > docs/release/signing-identities.json; get_signed --signing 60 --sums "$sums" --system macos; git checkout -q docs
  check "signed-files: refuses a pinned key that is no fingerprint" 'refused "no release key is pinned" && nothing'
  for c in ".display_title |= sub(\"$sha\"; \"$beside\")" '.display_title = "Sign v1.0.1 from candidate"' '.display_title |= sub("v1.0.1"; "v1.0.2")' \
    '.event = "push"' '.head_branch = "fix/x"' '.conclusion = "failure"' '.status = "in_progress"'; do
    fresh; set_state "(.runs[\"release-sign-stable.yml\"][0]) |= ($c)"; get_signed --signing 60 --sums "$sums" --system linux
    check "signed-files: refuses a signing run with ${c:0:44}" 'refused "is not a green signing run of v1.0.1" && nothing'
  done
  fresh; set_state "(.runs[\"release-sign-stable.yml\"][0]).head_sha = \"$beside\""; get_signed --signing 60 --sums "$sums" --system linux
  check "signed-files: refuses a signing run on a commit beside main" 'refused "did not run on a commit of main" && nothing'
  fresh; set_state '.runs["ci.yml"] = .runs["release-sign-stable.yml"] | .runs["release-sign-stable.yml"] = []'; get_signed --signing 60 --sums "$sums" --system linux
  check "signed-files: refuses a run of another workflow with that title" 'refused "is not a green signing run of v1.0.1" && nothing'
  fresh; echo bad > "$work/new"; resign SHA256SUMS.asc; get_signed --signing 60 --sums "$sums" --system linux
  check "signed-files: refuses a signature that is none" 'refused "does not verify" && nothing'
  fresh; gpg --homedir "$base/other" --batch --quiet --armor --detach-sign < "$b/release/SHA256SUMS" > "$work/new"; resign SHA256SUMS.asc; get_signed --signing 60 --sums "$sums" --system macos
  check "signed-files: refuses the signature of another key" 'refused "does not verify" && nothing'
  fresh; echo "{\"pgp_fingerprint\": \"$(printf 'A%.0s' $(seq 40))\"}" > docs/release/signing-identities.json; get_signed --signing 60 --sums "$sums" --system macos; git checkout -q docs
  check "signed-files: refuses a key that is in the file but not the pinned one" 'refused "not signed with the pinned release key" && nothing'
}

# --- the inputs of a run, and the title that GitHub makes from them
hex=$(printf 'a%.0s' $(seq 64)) commit=$(printf 'b%.0s' $(seq 40))
given() { # given SYSTEM input=value ...: what app-test-inputs.sh says about them. The title goes to $title
  local system=$1 workflow kv name options=()
  env=()
  shift
  case "$system" in macos) workflow=macos-qa.yml ;; linux) workflow=linux-smoke.yml ;; *) workflow=rc-smoke.yml ;; esac
  for kv in "$@"; do
    options+=(-f "$kv")
    name=$(tr '[:lower:]' '[:upper:]' <<< "${kv%%=*}")
    case "$name" in SHA | SUMS) name=EXPECTED_$name ;; esac
    env+=("$name=${kv#*=}")
  done
  mkdir -p "$FAKE"
  echo '{"next": 1, "releases": [], "runs": {}, "heads": {"main": "x"}}' > "$FAKE/state.json"
  gh workflow run "$workflow" --ref main "${options[@]}"
  title=$(jq -r '.runs[][0].display_title' "$FAKE/state.json")
  : > "$work/env"
  run env GITHUB_ENV="$work/env" "${env[@]}" ci/release/app-test-inputs.sh "$system"
}
kind() { [[ $rc -eq 0 && "$(cat "$work/env")" == "KIND=$1" ]]; }
inputs() {
  export FAKE=$work/gh
  local s y n bad env
  for s in macos:macOS linux:Linux windows:Windows; do
    y=${s%:*} n=${s#*:}
    given "$y" tag=v1.0.1 sha="$commit" sums="$hex"
    check "inputs: $y, the published files" 'kind release && [[ "$title" == "$n app test of v1.0.1, SHA256SUMS $hex" ]]'
    given "$y" tag=v1.0.1 sha="$commit"
    check "inputs: $y, a release without its checksum has a title that counts nowhere" 'kind release && [[ "$title" == *" of v1.0.1" && "$title" != *"app test"* ]]'
    given "$y" tag=v1.0.1 sha="$commit" build=50 files="$hex"
    check "inputs: $y, the files of a build" 'kind build && [[ "$title" == "$n app test of v1.0.1, build 50, files $hex" ]]'
    given "$y" tag=v1.0.1 sha="$commit" build=50
    check "inputs: $y, refuses a build without its checksum" 'refused "build and files go together"'
    given "$y" tag=v1.0.1 sha="$commit" files="$hex"
    check "inputs: $y, and a checksum without its build" 'refused "build and files go together"'
    given "$y" tag=v1.0.1 sha="$commit" build=50 files="$hex" sums="$hex"
    check "inputs: $y, refuses a build and a published checksum at once" 'refused "tests nothing that is signed, published or updated to"'
    given "$y" tag=v1.0.1 sha="$commit" sums="$hex" signing=60
    check "inputs: $y, refuses a signing run for a test of the published files" 'refused "signing goes with manifest, or with check=start"'
    for bad in "tag=v1.0.1, build 50" "sha=main" "sums=${hex}a" "files=$hex, x" "build=50, files" "signing=x"; do
      given "$y" tag=v1.0.1 sha="$commit" "$bad"
      check "inputs: $y, refuses ${bad:0:24}" 'refused "${bad%%=*} must be"'
    done
  done
  for s in macos:macOS linux:Linux; do
    y=${s%:*} n=${s#*:}
    given "$y" tag=v1.0.0 sha="$commit" update_to=1.0.1 manifest="$hex" signing=60
    check "inputs: $y, the update before the release" 'kind signed && [[ "$title" == "$n update test before release from v1.0.0 to v1.0.1, update manifest $hex" ]]'
    given "$y" tag=v1.0.0 sha="$commit" update_to=1.0.1 manifest="$hex" only=updates
    check "inputs: $y, of some steps only has another title" 'kind signed && [[ "$title" == "$n update test before release (some steps) from"* ]]'
    given "$y" tag=v1.0.1 sha="$commit" build=50 files="$hex" only=updates
    check "inputs: $y, so has a build's test of some steps" 'kind build && [[ "$title" == "$n app test (some steps) of"* ]]'
    given "$y" tag=v1.0.0 sha="$commit" update_to=1.0.1
    check "inputs: $y, the update after the release" 'kind release && [[ "$title" == "$n update test from v1.0.0 to v1.0.1" ]]'
    given "$y" tag=v1.0.1 sha="$commit" update_to=1.0.2 sums="$hex"
    check "inputs: $y, refuses an update that is called an app test" 'refused "is no app test of sums"'
    given "$y" tag=v1.0.1 sha="$commit" manifest="$hex"
    check "inputs: $y, refuses a manifest without the version" 'refused "manifest goes with update_to"'
    given "$y" tag=v1.0.1 sha="$commit" update_to=1.0.2 sums="$hex" manifest="$hex"
    check "inputs: $y, refuses a manifest with sums" 'refused "manifest goes with update_to and without sums"'
    given "$y" tag=v1.0.1 sha="$commit" build=50 files="$hex" update_to=1.0.2
    check "inputs: $y, refuses a build with an update" 'refused "tests nothing that is signed, published or updated to"'
    given "$y" tag=v1.0.1 sha="$commit" update_to=1.0.2 manifest=x
    check "inputs: $y, refuses a manifest that is no checksum" 'refused "manifest must be"'
    given "$y" tag=v1.0.1 sha="$commit" "update_to=1.0.2, update manifest $hex"
    check "inputs: $y, refuses an update_to that writes another title" 'refused "update_to must be"'
  done
  for s in macos linux; do
    given "$s" tag=v1.0.1 sha="$commit"; run env GITHUB_ENV="$work/env" "${env[@]}" CHECK=start EXPECTED_SUMS="$hex" ci/release/app-test-inputs.sh "$s"
    check "inputs: $s, has no start test" 'refused "only the Windows workflow has a start test"'
  done
  given windows tag=v1.0.0 sha="$commit" update_to=1.0.1 update_sha="$commit" update_sums="$hex" signing=60
  check "inputs: windows, the update before the release" 'kind release && [[ "$title" == "Windows update test before release from v1.0.0 to v1.0.1, SHA256SUMS $hex" ]]'
  given windows tag=v1.0.0 sha="$commit" update_to=1.0.1 update_sha="$commit"
  check "inputs: windows, the update after the release" 'kind release && [[ "$title" == "Windows update test from v1.0.0 to v1.0.1" ]]'
  given windows tag=v1.0.0 sha="$commit" update_to=1.0.1
  check "inputs: windows, refuses an update without its commit" 'refused "needs update_to and update_sha"'
  given windows tag=v1.0.0 sha="$commit" update_sums="$hex" update_sha="$commit"
  check "inputs: windows, refuses the checksum of an update without the version" 'refused "needs update_to and update_sha"'
  given windows tag=v1.0.0 sha="$commit" update_to=1.0.1 update_sha="$commit" update_sums="$hex, x"
  check "inputs: windows, refuses an update_sums that writes another title" 'refused "update_sums must be"'
  given windows tag=v1.0.1 sha="$commit" update_to=1.0.2 update_sha="$commit" sums="$hex"
  check "inputs: windows, refuses an update that is called an app test" 'refused "is no app test of sums"'
  given windows tag=v1.0.0 sha="$commit" update_to=1.0.1 update_sha="$commit" signing=60
  check "inputs: windows, refuses a signing run for the update after the release" 'refused "signing goes with"'
  given linux tag=v1.0.0 sha="$commit" update_to=1.0.1; run env GITHUB_ENV="$work/env" "${env[@]}" UPDATE_SUMS="$hex" ci/release/app-test-inputs.sh linux
  check "inputs: linux, has no update_sums" 'refused "only the Windows workflow has update_sha"'
  given windows tag=v1.0.1 sha="$commit"; run env GITHUB_ENV="$work/env" "${env[@]}" UPDATE_TO=1.0.2 MANIFEST="$hex" ci/release/app-test-inputs.sh windows
  check "inputs: windows, refuses a manifest" 'refused "takes update_sums, not manifest"'
  run env GITHUB_ENV="$work/env" "${env[@]}" CHECK=nothing ci/release/app-test-inputs.sh windows
  check "inputs: refuses an unknown check" 'refused "check must be app or start"'
  run env GITHUB_ENV="$work/env" "${env[@]}" ci/release/app-test-inputs.sh beos
  check "inputs: refuses an unknown system" 'refused "unknown system"'
  given windows tag=v1.0.1 sha="$commit" sums="$hex" check=start signing=60
  check "inputs: windows, the start test of the signed installer" 'kind signed && [[ "$title" == "Windows start test of v1.0.1, SHA256SUMS $hex" ]]'
  given windows tag=v1.0.1 sha="$commit" check=start
  check "inputs: windows, refuses it without the checksum" 'refused "the start test needs sums"'
  given windows tag=v1.0.2-rc.1 sha="$commit" sums="$hex" check=start
  check "inputs: windows, refuses it for a candidate, whose installer is not signed" 'refused "of a stable version"'
  given windows tag=v1.0.1 sha="$commit" build=50 files="$hex" check=start
  check "inputs: windows, refuses it for a build, whatever the title says" 'refused "tests nothing that is signed, published or updated to"'
}

# --- the steps of the three workflows that fetch what a run tests: they refuse files with another checksum than the title names
step() { # step WORKFLOW NAME: runs that step's script, as the runner does, with the variables in `env`. NAME `first` is the job's first script
  python3 -I - "$WORKFLOWS/$1" "$2" > "$work/step" <<'PY'
import re, sys, textwrap
steps = re.split(r"(?m)^      - ", open(sys.argv[1], encoding="utf-8").read().split("\n    steps:\n", 1)[1])[1:]
scripts = [s for s in steps if re.search(r"(?m)^        run:", s)]
[found] = scripts[:1] if sys.argv[2] == "first" else [s for s in scripts if s.startswith(f"name: {sys.argv[2]}\n")]
script = found.split("\n        run:", 1)[1]
print(textwrap.dedent(script[2:].lstrip("\n")) if script.startswith(" |") else script.strip())
PY
  : > "$work/env"
  rm -rf "$work/temp" && mkdir "$work/temp"
  run env PATH="$work/tools:$PATH" GNUPGHOME="$work/keys" GITHUB_WORKSPACE="$PWD" GITHUB_ENV="$work/env" RUNNER_TEMP="$work/temp" OUT="$work/temp" REPO=o/r "${env[@]}" bash -eo pipefail "$work/step"
}
found() { # found VARIABLE LIST: the step gave the later ones that file, and LIST has its name and checksum
  local f
  f=$(sed -n "s/^$1=//p" "$work/env")
  [[ -s "$f" ]] && grep -qx "$(sum "$f")  ${f##*/}" "$2"
}
found_all() { # found_all LIST: every file that the later steps of $system take
  if [[ $system == linux ]]; then found DEB "$1" && found APPIMAGE "$1"; else found ASSET "$1" && { [[ $system != windows ]] || [[ "$KIND_OF" == build ]] || found ASSET_FOR_WINDOWS "$1"; }; fi
}
none_found() { ! grep -q "ASSET\|DEB\|APPIMAGE" "$work/env"; }
downloads() {
  local s system workflow name wrong env id f KIND_OF
  local serve="The signed files of the newer version, as Latest on this machine's github.com"
  wrong=$(printf '0%.0s' $(seq 64))
  mkdir -m 700 "$work/keys"; mkdir -p "$work/tools" ci/update-test
  printf '#!/bin/sh\nfor last; do :; done; echo "$last"\n' > "$work/tools/cygpath"
  printf '#!/bin/sh\necho macOS\n' > "$work/tools/sw_vers"
  command -v sha256sum > /dev/null || printf '#!/bin/sh\nexec shasum -a 256 "$@"\n' > "$work/tools/sha256sum"
  command -v shasum > /dev/null || printf '#!/bin/sh\nshift 2; exec sha256sum "$@"\n' > "$work/tools/shasum"
  printf '#!/bin/sh\necho "$@" > "%s"\n' "$work/started" > ci/update-test/start.sh
  cp "$root/ci/update-test/fetched.sh" ci/update-test/
  chmod +x "$work/tools"/* ci/update-test/*
  cp docs/release/release-key.asc docs/release/ci-release-key.asc
  release() { # v1.0.1 is published
    fresh; id=900
    for f in "$b/release"/*; do cp "$f" "$FAKE/asset-$id"; id=$((id + 1)); sum "$f"; done >> "$FAKE/attested"
    (cd "$b/release" && printf '%s\n' *) | jq -R . | jq -s '[to_entries[] | {id: (900 + .key), name: .value}]' > "$FAKE/assets"
    jq --slurpfile a "$FAKE/assets" '.releases = [{id: 2, tag_name: "v1.0.1", draft: false, prerelease: true, assets: $a[0]}]' "$FAKE/state.json" > "$FAKE/s" && mv "$FAKE/s" "$FAKE/state.json"
  }
  for s in "macos|macos-qa.yml|Download the dmg and verify it as the release notes describe" "windows|rc-smoke.yml|Download the installer and verify it against SHA256SUMS" \
    "linux|linux-smoke.yml|Download the .deb and the AppImage and verify them as the release notes describe"; do
    IFS='|' read -r system workflow name <<< "$s"
    env=(TAG=v1.0.1 EXPECTED_SHA="$sha" BUILD=50 FILES=x); step "$workflow" first
    check "downloads: $system, the run's inputs are checked first" 'refused "files must be a SHA-256"'
    KIND_OF=build
    env=(KIND=build TAG=v1.0.1 EXPECTED_SHA="$sha" BUILD=50 FILES="$want"); fresh; step "$workflow" "$name"
    check "downloads: $system, the files of the build go to the later steps" '[[ $rc -eq 0 ]] && found_all "$base/want" && grep -q "NOT CHECKED" "$work/out"'
    env[4]=FILES=$wrong; fresh; step "$workflow" "$name"
    check "downloads: $system, refuses a build with another checksum than the title names" 'refused "have the checksum $want, not $wrong" && none_found'
    KIND_OF=release
    env=(KIND=release TAG=v1.0.1 EXPECTED_SHA="$sha" EXPECTED_SUMS="$sums"); release; step "$workflow" "$name"
    check "downloads: $system, the published files go to the later steps" '[[ $rc -eq 0 ]] && found_all "$b/release/SHA256SUMS"'
    env[3]=EXPECTED_SUMS=$wrong; release; step "$workflow" "$name"
    check "downloads: $system, refuses a release with another SHA256SUMS than the title names" 'refused "SHA256SUMS is $sums, not $wrong" && none_found'
    if [[ "$system" == windows ]]; then
      env=(KIND=signed TAG=v1.0.1 EXPECTED_SHA="$sha" EXPECTED_SUMS="$sums" SIGNING=60); fresh; step "$workflow" "$name"
      check "downloads: windows, the signed installer goes to the start test and to the check of its signature" '[[ $rc -eq 0 ]] && found_all "$b/release/SHA256SUMS"'
      env[3]=EXPECTED_SUMS=$wrong; fresh; step "$workflow" "$name"
      check "downloads: windows, refuses signed files with another SHA256SUMS than the title names" 'refused "SHA256SUMS of v1.0.1 is $sums, not $wrong" && none_found'
      continue
    fi
    env=(TAG=v1.0.0 UPDATE_TO=1.0.1 MANIFEST="$manifest" SIGNING=60); fresh; rm -f "$work/started"; step "$workflow" "$serve"
    check "downloads: $system, the signed files go to the stand-in" '[[ $rc -eq 0 && "$(cat "$work/started")" == "o/r $work/temp/signed v1.0.1 $work/temp/served.log" ]]'
    env[2]=MANIFEST=$wrong; fresh; rm -f "$work/started"; step "$workflow" "$serve"
    check "downloads: $system, refuses another update manifest than the title names" 'refused "stable-update.json of v1.0.1 is $manifest, not $wrong" && [[ ! -e "$work/started" ]]'
    step "$workflow" "The app took the update from the stand-in"
    check "downloads: $system, a run whose app took nothing from the stand-in fails" 'refused "the app did not take"'
  done
  f="if: \${{ inputs.check == 'start' || inputs.sums && !contains(inputs.tag, '-') }}"
  check "downloads: windows, the signature is checked in the start test and in the app test of a published stable version" \
    'grep -A1 -F "name: Windows accepts the installer" "$WORKFLOWS/rc-smoke.yml" | grep -F -- "$f" > /dev/null'
}

# --- the stand-in for github.com, on another port and without touching what this machine trusts
stand_in() {
  local port path server
  mkdir "$work/feed" "$work/tls"; echo '{"version": "1.0.1"}' > "$work/feed/stable-update.json"; echo sig > "$work/feed/stable-update.json.asc"; echo app > "$work/feed/app"; ln -s "$work/out" "$work/feed/link"
  run "$root/ci/update-test/certificate.sh" "$work/tls"
  check "stand-in: the authority's key is gone once the certificate is made" '[[ $rc -eq 0 && -s "$work/tls/ca.crt" && -s "$work/tls/key.pem" && ! -e "$work/tls/ca.key" ]]'
  port=$(python3 -I -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1])')
  python3 -I "$root/ci/update-test/serve-as-latest.py" o/r "$work/feed" v1.0.1 "$work/tls/chain.crt" "$work/tls/key.pem" "$work/served" "$port" > "$work/server" 2>&1 &
  server=$!
  get() { rc=0; code=$(curl -s --path-as-is -m 5 --cacert "$work/tls/ca.crt" --resolve "github.com:$port:127.0.0.1" -A "${agent:-dashpay-desktop/1.0.0}" -o "$work/out" -w '%{http_code}' "https://github.com:$port/$1") || rc=$?; }
  for _ in $(seq 100); do get o/r/releases/latest/download/stable-update.json; [[ $rc -ne 0 ]] || break; sleep 0.1; done
  check "stand-in: serves the update manifest as github.com's Latest" '[[ $code == 200 ]] && cmp -s "$work/out" "$work/feed/stable-update.json"'
  check "stand-in: its key is gone before it answers" '[[ ! -e "$work/tls/key.pem" ]]'
  for path in o/r/releases/latest/download/nothing o/r/releases/download/v1.0.2/app x/r/releases/latest/download/app o/r/releases/latest/download/../../../etc/hostname o/r/releases/latest/download/link o/r; do
    get "$path"
    check "stand-in: has no $path" '[[ $code == 404 ]]'
  done
  fetched() { run "$root/ci/update-test/fetched.sh" "$work/served" o/r v1.0.1 app; }
  get o/r/releases/latest/download/stable-update.json.asc; fetched
  check "stand-in: a run whose app did not take the new file from it proves nothing" 'refused "did not take download/v1.0.1/app"'
  agent=curl/8; get o/r/releases/download/v1.0.1/app; agent=; fetched
  check "stand-in: nor when something else than the app did" 'refused "did not take download/v1.0.1/app"'
  get o/r/releases/download/v1.0.1/app; fetched
  check "stand-in: with all three taken by the app, it passes" '[[ $rc -eq 0 ]]'
  kill "$server"
  run env -u GITHUB_ACTIONS RUNNER_TEMP="$work" "$root/ci/update-test/start.sh" o/r "$work/feed" v1.0.1 "$work/log"
  check "stand-in: refuses any machine but a runner" 'refused "only runs on a throwaway runner" && [[ ! -e "$work/update-test" ]]'
  # start.sh with every program that would change this machine replaced: the server never runs, and curl answers from $work/answer.
  mkdir "$work/tools" "$work/temp"
  for path in install update-ca-certificates security dscacheutil killall nohup sleep; do printf '#!/bin/sh\nexit 0\n' > "$work/tools/$path"; done
  printf '#!/bin/sh\nexec cat > /dev/null\n' > "$work/tools/tee"
  printf '#!/bin/sh\nexec "$@"\n' > "$work/tools/sudo"
  printf '#!/bin/sh\n. "%s"\n' "$work/answer" > "$work/tools/curl"
  chmod +x "$work/tools"/*
  start() { # start REPO DIR TAG: on a runner whose curl does what $work/answer says
    rm -rf "$work/temp/update-test"; [[ -z "${twice:-}" ]] || mkdir "$work/temp/update-test"
    run env PATH="$work/tools:$PATH" GITHUB_ACTIONS=true RUNNER_TEMP="$work/temp" "$root/ci/update-test/start.sh" "$1" "$2" "$3" "$work/log"
  }
  echo "rm '$work/temp/update-test/key.pem'; cp '$work/feed/stable-update.json' '$work/temp/update-test/got'" > "$work/answer"
  start o/r "$work/feed" v1.0.1
  check "stand-in: starts when github.com answers with this version's manifest" '[[ $rc -eq 0 ]] && grep -q "github.com serves v1.0.1 as Latest" "$work/out"'
  start o "$work/feed" v1.0.1
  check "stand-in: refuses a repository without its owner" 'refused "the repository must be"'
  start o/r "$work/feed" v1.0.1-rc.1
  check "stand-in: refuses a candidate" 'refused "the tag must be"'
  start o/r "$work/tls" v1.0.1
  check "stand-in: refuses files without an update manifest" 'refused "has no update manifest"'
  twice=1; start o/r "$work/feed" v1.0.1; twice=
  check "stand-in: refuses a second one on the machine" 'refused "there is a stand-in already"'
  echo "rm '$work/temp/update-test/key.pem'; echo other > '$work/temp/update-test/got'" > "$work/answer"; start o/r "$work/feed" v1.0.1
  check "stand-in: refuses when github.com answers with another manifest" 'refused "does not answer with this version"'
  echo "cp '$work/feed/stable-update.json' '$work/temp/update-test/got'" > "$work/answer"; start o/r "$work/feed" v1.0.1
  check "stand-in: refuses while the server's key is still there" 'refused "key is still there"'
  echo "exit 7" > "$work/answer"; start o/r "$work/feed" v1.0.1
  check "stand-in: refuses when nothing answers" 'refused "does not answer"'
  run env RUNNER_TEMP="$work" "$root/ci/update-test/stop.sh"
  check "stand-in: its end changes nothing where it never started" '[[ $rc -eq 0 && ! -s "$work/out" ]]'
  printf '#!/bin/sh\necho Darwin\n' > "$work/tools/uname"
  printf '#!/bin/sh\nexit 0\n' > "$work/tools/pkill"
  printf '#!/bin/sh\nexec /bin/sleep 60\n' > "$work/tools/dscacheutil"
  printf '#!/bin/sh\necho "$1" >> "%s"\n' "$work/asked" > "$work/tools/security"
  chmod +x "$work/tools"/*
  mkdir -p "$work/temp/update-test"; SECONDS=0
  run env PATH="$work/tools:$PATH" RUNNER_TEMP="$work/temp" DW_STOP_SECONDS=1 "$root/ci/update-test/stop.sh"
  check "stand-in: its end goes on when a command waits" '[[ $rc -eq 0 && $SECONDS -lt 30 && ! -e "$work/temp/update-test" ]] &&
    grep -q "not done: dscacheutil -flushcache" "$work/out" && [[ "$(cat "$work/asked")" == delete-certificate ]]'
}

group() { # group NAME: its cases in a copy of the repository
  work=$base/$1
  mkdir "$work" && cp -R "$base/repo" "$work/repo"
  cd "$work/repo"
  "$1"
  exit "$fail"
}
groups=(pe build build_runs signed signed_runs inputs downloads stand_in)
((!$#)) || groups=("$@")
pids=()
for g in "${groups[@]}"; do
  (group "$g") > "$base/$g.out" 2>&1 &
  pids+=($!)
done
for p in "${pids[@]}"; do wait "$p" || fail=1; done
for g in "${groups[@]}"; do cat "$base/$g.out"; done
exit "$fail"
