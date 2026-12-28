#!/usr/bin/env bash
# A stable version's way from the signed files to Latest and back (docs/release/STABLE-SIGNING.md, "Ship a version"):
# release-publish.sh with DW_UNDER_TEST=1, promotion-gate.sh, promote.sh, stored-formats.sh and release-page.py, in a
# throwaway repository and against fake-github.py. No network. The groups of cases run side by side, each in its own
# copy of both. After every write of a run, Latest is looked at: a version
# under test must never be it.
# shellcheck disable=SC2016,SC2034,SC2329 # check() takes expressions as strings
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
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null GIT_CONFIG_COUNT=0 DW_RETRY_SECONDS=0 GH_TOKEN=x

# --- the repository: v1.0.0 is Latest; v1.0.1 follows; v1.1.0 also changes a stored format
git init -q --bare "$work/origin"
git init -q -b main "$work/repo"
cd "$work/repo"
git config user.name t
git config user.email t@example.invalid
git remote add origin "$work/origin"
mkdir -p ci docs/release rust/crates/dw-vault/src rust/crates/dw-app
cp -R "$root/ci/release" "$root/ci/github" ci/
printf '%s\n' '# the list of this small repository' 'rust/crates/dw-vault/src/file.rs FORMAT' 'rust/crates/dw-vault/src/file.rs type:Stored' > ci/release/stored-formats.txt
cp "$root/rust/crates/dw-app/tauri.conf.json" rust/crates/dw-app/
vault() { printf '%s\n' "pub(crate) const FORMAT: u32 = $1;" '#[derive(Serialize)]' '#[serde(rename_all = "camelCase")]' 'pub enum Stored {' '    /// Words.' '    New,' "    Paid,${2:+ $2,}" '}' > rust/crates/dw-vault/src/file.rs; }
vault 1
printf '%s\n' '# Notes' '<!-- candidate -->' 'candidate words' '<!-- /candidate -->' 'What is new.' > docs/release/1.0.1-notes.md
save() { git add -A && git commit -q -m "$1"; }
save one && git tag v1.0.0 && git tag v0.9.0
echo a > a && save two && git tag v1.0.1
vault 2
save three && git tag v1.1.0
git push -q origin main --tags

mkdir "$work/bin"
cp "$root/ci/release/fake-github.py" "$work/bin/gh"
if ! command -v sha256sum > /dev/null; then printf '#!/usr/bin/env bash\nexec shasum -a 256 "$@"\n' > "$work/bin/sha256sum"; chmod +x "$work/bin/sha256sum"; fi
export PATH="$work/bin:$PATH"

# --- the signed files of a version, as release-attach.sh leaves them
sum() { sha256sum "$1" | cut -d' ' -f1; }
signed() { # signed VERSION: $work/VERSION/{dist,feed,signed-manifest.json}
  local d=$work/$1 s
  mkdir -p "$d/dist" "$d/feed"
  python3 -I "$root/ci/release/build-fixture.py" "$d/build" "$1"
  cp "$d/build/release"/* "$d/dist/"
  mv "$d/dist"/*.app.tar.gz "$d/feed/"
  echo signature > "$d/dist/SHA256SUMS.asc"
  echo '{}' > "$d/feed/stable-update.json"
  echo signature > "$d/feed/stable-update.json.asc"
  (cd "$d" && for s in dist/* feed/*; do jq -n --arg n "${s#*/}" --arg h "$(sum "$s")" '{($n): $h}'; done) |
    jq -s --arg v "$1" '{schema: 1, version: $v, pgp_fpr: ("A" * 40), apple_team_id: "TESTTEAM01", windows_leaf_sha256: ("sha256:" + "b" * 64), files: add}' > "$d/signed-manifest.json"
}
signed 1.0.1
signed 1.1.0
# early VERSION [FILE]: the checksum over the build's files that build-files.sh prints, or that checksum for the published SHA256SUMS in FILE
early() {
  local exe=dashpay-desktop-$1-windows-x64-setup.exe
  sed "s/^[0-9a-f]*  $exe\$/$(sum "$work/$1/build/dist-windows/$exe")  $exe/" "${2:-$work/$1/dist/SHA256SUMS}" | LC_ALL=C sort -k2 > "$work/early"
  sum "$work/early"
}

# --- GitHub: v1.0.0 is out, and every run is green
fresh() { # fresh DIR: a new GitHub in it
  export FAKE=$1
  rm -rf "$FAKE" && mkdir -p "$FAKE"
  local v ci='{status: "completed", conclusion: "success", event: "workflow_dispatch", created_at: "2026-01-02T00:00:00Z"}'
  jq -n "{next: 1, latest: 1, writes: 0, issues: {}, runs: {\"ci.yml\": [$ci + {id: 71}], \"nightly.yml\": [$ci + {id: 72}], \"macos-qa.yml\": [], \"rc-smoke.yml\": [], \"linux-smoke.yml\": []},
    releases: [{id: 1, tag_name: \"v1.0.0\", draft: false, prerelease: false, body: \"\", assets: [{name: \"stable-update.json\"}, {name: \"stable-update.json.asc\"}], author: {login: \"github-actions[bot]\"}, published_at: \"2026-01-01T00:00:00Z\"}]}" > "$FAKE/state.json"
  : > "$FAKE/history"
}
state() { jq -r "$1" "$FAKE/state.json"; }
set_state() { jq "$1" "$FAKE/state.json" > "$FAKE/s" && mv "$FAKE/s" "$FAKE/state.json"; }
app_run() { # app_run WORKFLOW TITLE CONCLUSION [ID]
  set_state ".runs[\"$1\"] += [{id: ${4:-80}, status: \"completed\", conclusion: \"$3\", display_title: \"$2\", head_sha: \"$(git rev-parse main)\", created_at: \"2026-01-03T00:00:${4:-80}Z\"}]"
}
without() { set_state ".runs[\"$1\"] |= map(select(.display_title | contains(\"$2\") | not))"; } # without WORKFLOW TITLE
plan_url=https://github.com/o/r/pull/9#issuecomment-500
tested() { # tested VERSION: green app runs of exactly its files, and the result of the test plan from every version before
  local s v
  s=$(sum "$work/$1/dist/SHA256SUMS")
  app_run macos-qa.yml "macOS app test of v$1, SHA256SUMS $s" success 11
  app_run rc-smoke.yml "Windows app test of v$1, SHA256SUMS $s" success 12
  app_run linux-smoke.yml "Linux app test of v$1, SHA256SUMS $s" success 13
  for v in v0.9.0 v1.0.0 v1.0.1; do # updated to this one before it was Latest
    [[ "$v" != "v$1" ]] || continue
    app_run macos-qa.yml "macOS update test before release from $v to v$1, update manifest $(sum "$work/$1/feed/stable-update.json")" success 14
    app_run linux-smoke.yml "Linux update test before release from $v to v$1, update manifest $(sum "$work/$1/feed/stable-update.json")" success 15
  done
  set_state ".people = {tester: \"write\"} | .texts[\"500\"] = {user: {login: \"tester\"}, body: \"Every step passed on Linux.\r\n\r\nTest plan passed: v0.9.0 to v$1, SHA256SUMS $s\r\nTest plan passed: v1.0.0 to v$1, SHA256SUMS $s\r\nTest plan passed: v1.0.1 to v$1, SHA256SUMS $s\r\n\"}"
}
publish() { # publish VERSION [prepare|publish]: as release-publish-signed.yml runs it. Sets rc
  local m
  rc=0
  for m in ${2:-prepare publish}; do
    # A shell in between takes the "Killed" notice of a script that is killed.
    bash -c '"$@"; exit $?' _ env GITHUB_EVENT_NAME=workflow_dispatch GITHUB_REF="refs/tags/v$1" GITHUB_SHA="$(git rev-parse "v$1^{commit}")" \
      GITHUB_REPOSITORY=o/r GITHUB_RUN_ID=5 GITHUB_RUN_NUMBER=5 DW_SIGNED_DISPATCH=1 DW_SIGNING_REQUIRED=1 DW_UNDER_TEST=1 VERSION="$1" \
      DIST="$work/$1/dist" FEED="$work/$1/feed" SIGNED_MANIFEST="$work/$1/signed-manifest.json" OUT="$FAKE/out" \
      ci/github/release-publish.sh "$m" >> "$FAKE/log" 2>&1 || rc=$?
    # The workflow attests what `prepare` staged before it publishes.
    [[ "$m" != prepare || $rc -ne 0 ]] || for f in "$FAKE"/out/attest/*; do sum "$f"; done >> "$FAKE/attested"
    [[ $rc -eq 0 ]] || break
  done
  cp "$FAKE/log" "$work/out" 2> /dev/null || true
}
run() { rc=0; "$@" > "$work/out" 2>&1 || rc=$?; }
gate() { run ci/release/promotion-gate.sh --tag "$1" --repo o/r --record "$work/record.md" ${2:+--plan-result "$2"}; }
promote() { # v1.1.0 changes a stored format, so its promotion names the result of the test plan
  local plan=
  [[ "$1" != v1.1.0 ]] || plan=$plan_url
  run ci/release/promote.sh "$@" ${plan:+--plan-result "$plan"} --repo o/r
}
refused() { [[ $rc -ne 0 ]] && grep -qF -- "$1" "$work/out"; }
rel() { state ".releases[] | select(.tag_name == \"$1\") | $2"; }
latest() { gh api repos/o/r/releases/latest --jq .tag_name; }
never_latest() { ! grep -qx "$1" "$FAKE/history"; }
published_whole() { [[ "$(rel "$1" '"\(.draft) \(.prerelease) \(.assets | length)"')" == "false true 12" && "$(state '.releases | length')" == 2 ]]; }

# good [VERSION]: the version is published as a pre-release and tested. Published once, then copied.
good() {
  export FAKE=$work/gh
  rm -rf "$FAKE" && cp -R "$base/published-${1:-1.0.1}" "$FAKE"
}

bad="It loses the draft of a payment."

# An old version that came out after v1.0.0: without a word from us, GitHub falls back to it.
late_old() { set_state '.releases += [{id: 99, tag_name: "v0.9.0", draft: false, prerelease: false, body: "", assets: .releases[-1].assets, author: .releases[-1].author}]'; }

publishing() {
  good; run gh api -X PATCH "repos/o/r/releases/$(rel v1.0.1 .id)" -H 'If-Match: "x"' -f name=x
  check "the stand-in refuses a conditional write, as GitHub does" 'refused "HTTP 400" && [[ $(state .writes) -eq 14 ]]'
  fresh "$work/gh"; publish 1.0.1
  check "publish: a pre-release with all 12 files" '[[ $rc -eq 0 ]] && published_whole v1.0.1'
  check "publish: Latest is v1.0.0 after every single write" '[[ $(wc -l < "$FAKE/history") -eq 14 ]] && never_latest v1.0.1 && [[ $(latest) == v1.0.0 ]]'
  check "publish: the page starts by saying that it is a pre-release under test, before the stable notes" \
    'rel v1.0.1 .body | head -n 3 | grep -q "Pre-release under test: v1.0.1 is not released yet" && rel v1.0.1 .body | grep -q "What is new" && ! rel v1.0.1 .body | grep -q "candidate words"'
  publish 1.0.1
  check "publish: again changes nothing" '[[ $rc -eq 0 && $(state .writes) -eq 14 ]]'
  set_state '(.releases[] | select(.tag_name == "v1.0.1") | .assets[0].digest) = "sha256:0"'; publish 1.0.1
  check "publish: a published release with other files is refused, before anything is written" 'refused "other files than signed-manifest.json" && [[ $(state .writes) -eq 14 ]]'

  fresh "$work/gh"; set_state '.releases += [{id: 9, tag_name: "v1.0.1", draft: true, prerelease: true, assets: [], author: {login: "someone"}}]'; publish 1.0.1 prepare
  check "publish: a draft that somebody else made is refused in prepare" 'refused "this workflow did not make" && [[ $(state .writes) -eq 0 ]]'
  fresh "$work/gh"; cp docs/release/1.0.1-notes.md "$work/notes"; python3 -c 'print("x" * 120800)' >> docs/release/1.0.1-notes.md; publish 1.0.1 prepare; cp "$work/notes" docs/release/1.0.1-notes.md
  check "publish: a page without room for the later promotion record is refused in prepare" '[[ $rc -ne 0 && $(state .writes) -eq 0 ]] && grep -q "125000" "$work/out"'
  fresh "$work/gh"; FAKE_CORRUPT=dashpay-desktop-1.0.1-linux-amd64.deb publish 1.0.1
  check "publish: a file that arrives damaged stops it as a draft" '[[ $rc -ne 0 && $(rel v1.0.1 .draft) == true ]]'
  publish 1.0.1
  check "publish: and the next run replaces that file and publishes" '[[ $rc -eq 0 ]] && published_whole v1.0.1'
  rc=0; DW_UNDER_TEST=1 DW_ALLOW_UNSIGNED_STABLE=1 GITHUB_EVENT_NAME=push GITHUB_REF=refs/tags/v1.0.1 GITHUB_SHA=$(git rev-parse v1.0.1) GITHUB_REPOSITORY=o/r VERSION=1.0.1 \
    DIST=$work/1.0.1/dist OUT=$work/o ci/github/release-publish.sh prepare > "$work/out" 2>&1 || rc=$?
  check "publish: the route is refused for anything but a signed dispatch" 'refused "is for a signed dispatch"'

}

publishing_faults() {
  # Every kind of write breaks in every way: refused, done but answered with an error, done and the runner gone.
  fault() { # fault N MODE
    local ok
    fresh "$work/f-$1-$2"
    FAIL_AT=$1 FAIL=$2 publish 1.0.1
    ok=$rc
    publish 1.0.1
    if [[ $ok -ne 0 && $rc -eq 0 ]] && published_whole v1.0.1 && never_latest v1.0.1 && [[ $(latest) == v1.0.0 ]]; then echo "ok"; else echo "first $ok then $rc"; cat "$FAKE/log"; fi > "$work/f-$1-$2.result"
}
for n in 1 2 8 13 14; do # the draft, the first, a middle and the last file, the publication
  for m in before after kill; do fault "$n" "$m" & done
  wait
done
for n in 1 2 8 13 14; do for m in before after kill; do
  cp "$work/f-$n-$m.result" "$work/out"
  check "publish: write $n breaks ($m); running it again finishes, and it was never Latest" '[[ $(head -n 1 "$work/out") == ok ]]'
done; done

}

promotion_gate() {
  good; gate v1.0.1
  check "gate: a published pre-release with green runs of exactly its files passes" '[[ $rc -eq 0 ]] && grep -q "may become Latest" "$work/out"'
  check "gate: it only reads" '[[ $(state .writes) -eq 14 ]]'
  check "gate: its record names the commit, the checksum and every run" \
    'grep -q "$(git rev-parse v1.0.1)" "$work/record.md" && grep -q "$(sum "$work/1.0.1/dist/SHA256SUMS")" "$work/record.md" && for r in 71 72 11 12 13; do grep -q "actions/runs/$r)" "$work/record.md" || exit 1; done'
  for w in macos-qa:macOS rc-smoke:Windows linux-smoke:Linux; do
    good; without "${w%:*}.yml" "app test"; gate v1.0.1
    check "gate: no ${w#*:} run is refused, with the command to start one" 'refused "${w#*:} app test: no green run for these files" && grep -q "gh workflow run ${w%:*}.yml" "$work/out"'
    good; app_run "${w%:*}.yml" "${w#*:} app test of v1.0.1, SHA256SUMS $(sum "$work/1.0.1/dist/SHA256SUMS")" failure 50; gate v1.0.1
    check "gate: a newer red ${w#*:} run is refused" 'refused "completed failure 50"'
  done
  good; set_state 'del(.runs["linux-smoke.yml"])'; gate v1.0.1
  check "gate: a test workflow that does not exist is refused" 'refused "cannot list the runs of linux-smoke.yml"'
  good; without macos-qa.yml "app test"; app_run macos-qa.yml "macOS app test of v1.0.1, SHA256SUMS $(sum "$work/1.1.0/dist/SHA256SUMS")" success; gate v1.0.1
  check "gate: a run of files with another checksum does not count" 'refused "macOS app test: no green run"'
  good; without macos-qa.yml "app test"; app_run macos-qa.yml "macOS app test (some steps) of v1.0.1, SHA256SUMS $(sum "$work/1.0.1/dist/SHA256SUMS")" success; gate v1.0.1
  check "gate: a run of only some steps does not count" 'refused "macOS app test: no green run"'
  good; set_state '.runs["rc-smoke.yml"][0].head_sha = "'"$(git commit-tree -m x 'HEAD^{tree}')"'"'; gate v1.0.1
  check "gate: a run on a commit that is not on main does not count" 'refused "did not run on a commit of main"'
}

# The app tests ran on the build's files, before the signing.
tested_early() { # tested_early [FILES]: v1.0.1 is published, and its app tests are early ones
  local w
  good
  for w in macos-qa:macOS:21 rc-smoke:Windows:22 linux-smoke:Linux:23; do
    without "${w%%:*}.yml" "app test"
    w=${w/:/.yml:}; app_run "${w%%:*}" "$(cut -d: -f2 <<< "$w") app test of v1.0.1, build 50, files ${1:-$early}" success "${w##*:}"
  done
  app_run rc-smoke.yml "Windows start test of v1.0.1, SHA256SUMS $published" success 24
}
asset() { # asset NAME FILE: the published NAME is FILE, and SHA256SUMS, its digest and its attestation say so too
  local id list=$FAKE/list
  id=$(rel v1.0.1 ".assets[] | select(.name == \"$1\") | .id"); cp "$2" "$FAKE/asset-$id"
  set_state "(.releases[] | select(.tag_name == \"v1.0.1\") | .assets[] | select(.name == \"$1\") | .digest) = \"sha256:$(sum "$2")\""
  [[ "$1" != SHA256SUMS ]] || { sum "$2" >> "$FAKE/attested"; return 0; }
  id=$(rel v1.0.1 '.assets[] | select(.name == "SHA256SUMS") | .id')
  sed "s/^[0-9a-f]*  $1\$/$(sum "$2")  $1/" "$FAKE/asset-$id" > "$list"; asset SHA256SUMS "$list"; published=$(sum "$list")
}
early_tests() {
  local early published exe=dashpay-desktop-1.0.1-windows-x64-setup.exe f w m
  early=$(early 1.0.1) published=$(sum "$work/1.0.1/dist/SHA256SUMS")
  m=$(sum "$work/1.0.1/feed/stable-update.json")
  tested_early; gate v1.0.1
  check "early: runs on the build's files count for the published ones" '[[ $rc -eq 0 ]] && grep -q "may become Latest" "$work/out"'
  check "early: the record names them, when they ran, the start test and the updates" \
    'grep -q "^| macOS app test, before the signing | .*runs/21)" "$work/record.md" && grep -q "^| Windows app test, before the signing | .*runs/22)" "$work/record.md" && grep -q "^| Linux app test, before the signing | .*runs/23)" "$work/record.md" && grep -q "^| Windows start test | .*runs/24)" "$work/record.md" && grep -q "^| macOS update test from v1.0.0 | .*runs/14)" "$work/record.md" && grep -q "^| Linux update test from v1.0.0 | .*runs/15)" "$work/record.md"'
  good; for f in rc-smoke:Windows:22 linux-smoke:Linux:23; do without "${f%%:*}.yml" "app test"; f=${f/:/.yml:}; app_run "${f%%:*}" "$(cut -d: -f2 <<< "$f") app test of v1.0.1, build 50, files $early" success "${f##*:}"; done
  app_run rc-smoke.yml "Windows start test of v1.0.1, SHA256SUMS $published" success 24; gate v1.0.1
  check "early: beside a run on the published files on another system" '[[ $rc -eq 0 ]]'

  tested_early "$(printf 'a%.0s' $(seq 64))"; gate v1.0.1
  check "early: a run whose title names other files does not count" 'refused "macOS app test: no green run for these files (newest: none)"'
  tested_early "$published"; gate v1.0.1
  check "early: nor one that names the published checksum as the build's" 'refused "macOS app test: no green run"'
  echo other > "$work/other"
  for f in linux-x86_64.AppImage linux-amd64.deb linux-x86_64.flatpak macos-universal.dmg macos-universal.app.tar.gz sbom-rust.cdx.json; do
    tested_early; published=$(sum "$work/1.0.1/dist/SHA256SUMS"); asset "dashpay-desktop-1.0.1-$f" "$work/other"; gate v1.0.1
    check "early: refused when the published $f is not the tested one" 'refused "app test: no green run for these files (newest: none)"'
  done
  tested_early; python3 -I ci/release/build-fixture.py "$work/another" 1.0.9; asset "$exe" "$work/another/release/dashpay-desktop-1.0.9-windows-x64-setup.exe"; gate v1.0.1
  check "early: refused when another installer was signed" 'refused "app test: no green run for these files (newest: none)"'
  tested_early; cp "$work/1.0.1/dist/$exe" "$work/longer"; printf 'evil' >> "$work/longer"; asset "$exe" "$work/longer"; gate v1.0.1
  check "early: refused when something hides behind the signature, and it says why" 'refused "app test: no green run for these files (newest: none)" && refused "the certificate table does not end the file"'
  tested_early; asset "$exe" "$work/1.0.1/build/dist-windows/$exe"; gate v1.0.1
  check "early: refused when the published installer is not signed" 'refused "no green run" && refused "the file carries no signature"'
  published=$(sum "$work/1.0.1/dist/SHA256SUMS")
  tested_early; id=$(rel v1.0.1 ".assets[] | select(.name == \"$exe\") | .id"); echo x >> "$FAKE/asset-$id"; gate v1.0.1
  check "early: refused when the downloaded installer is not the listed one" 'refused "is not the one that SHA256SUMS lists"'
  tested_early; FAIL_READ="releases/assets/$id" gate v1.0.1
  check "early: refused when it cannot be downloaded" 'refused "cannot download $exe"'

  for w in macos-qa:macOS rc-smoke:Windows linux-smoke:Linux; do
    tested_early; app_run "${w%:*}.yml" "${w#*:} app test of v1.0.1, build 51, files $early" failure 50; gate v1.0.1
    check "early: a newer red ${w#*:} run of the same files is refused" 'refused "${w#*:} app test: no green run for these files (newest: completed failure 50)"'
    tested_early; app_run "${w%:*}.yml" "${w#*:} app test of v1.0.1, SHA256SUMS $published" failure 51; gate v1.0.1
    check "early: so is a newer red ${w#*:} run on the published ones" 'refused "${w#*:} app test: no green run for these files (newest: completed failure 51)"'
    good; app_run "${w%:*}.yml" "${w#*:} app test of v1.0.1, build 50, files $early" failure 52; gate v1.0.1
    check "early: and a red ${w#*:} run on the build that is newer than a green one on the published files" 'refused "${w#*:} app test: no green run for these files (newest: completed failure 52)"'
    tested_early; app_run "${w%:*}.yml" "${w#*:} app test of v1.0.1, build 51, files $(printf 'b%.0s' $(seq 64))" failure 53; gate v1.0.1
    check "early: a red ${w#*:} run of other files changes nothing" '[[ $rc -eq 0 ]]'
  done
  tested_early; set_state '.runs["linux-smoke.yml"] |= map(.display_title |= sub("app test of"; "app test (some steps) of"))'; gate v1.0.1
  check "early: a run of only some steps does not count" 'refused "Linux app test: no green run"'
  tested_early; set_state '.runs["linux-smoke.yml"] |= map(.display_title |= sub("Linux app test of v1.0.1"; "Linux app test of v1.0.1, build 50"))'; gate v1.0.1
  check "early: nor one whose title has more in it" 'refused "Linux app test: no green run"'
  for w in macos-qa:macOS rc-smoke:Windows linux-smoke:Linux; do
    good; without "${w%:*}.yml" "app test"
    app_run "${w%:*}.yml" "${w#*:} app test of v1.0.1, build 1\\ncompleted success 777 $(git rev-parse main) ${w#*:} app test of v1.0.1, SHA256SUMS $published" failure 54; gate v1.0.1
    check "early: a line break in the title of a red ${w#*:} run makes no green one" 'refused "${w#*:} app test: no green run for these files (newest: none)"'
  done
  tested_early; set_state '.runs["macos-qa.yml"] |= map(if .id == 21 then .head_sha = "'"$(git commit-tree -m x 'HEAD^{tree}')"'" else . end)'; gate v1.0.1
  check "early: nor one on a commit that is not on main" 'refused "macOS app test: run 21 did not run on a commit of main"'
}

signed_tests() {
  local early published f w m
  early=$(early 1.0.1) published=$(sum "$work/1.0.1/dist/SHA256SUMS")
  m=$(sum "$work/1.0.1/feed/stable-update.json")
  tested_early; without rc-smoke.yml "start test"; gate v1.0.1
  check "start test: without it, an app test of the unsigned installer is not enough" 'refused "Windows start test: no green run for these files (newest: none none none)" && refused "gh workflow run rc-smoke.yml --ref main -f tag=v1.0.1 -f sha=$(git rev-parse v1.0.1) -f sums=$published -f check=start"'
  tested_early; app_run rc-smoke.yml "Windows start test of v1.0.1, SHA256SUMS $published" failure 60; gate v1.0.1
  check "start test: the newest one counts" 'refused "Windows start test: no green run for these files (newest: completed failure 60)"'
  tested_early; without rc-smoke.yml "start test"; app_run rc-smoke.yml "Windows start test of v1.0.1, SHA256SUMS $early" success 60; gate v1.0.1
  check "start test: one of other files does not count" 'refused "Windows start test: no green run"'
  tested_early; set_state '.runs["rc-smoke.yml"] |= map(if .id == 24 then .head_sha = "'"$(git commit-tree -m x 'HEAD^{tree}')"'" else . end)'; gate v1.0.1
  check "start test: nor one on a commit that is not on main" 'refused "Windows start test: run 24 did not run on a commit of main"'
  good; gate v1.0.1
  check "start test: not asked when the whole app test ran on the signed installer" '[[ $rc -eq 0 ]] && ! grep -q "start test" "$work/record.md"'

  for w in macos-qa:macOS linux-smoke:Linux; do
    good; without "${w%:*}.yml" "from v1.0.0"; gate v1.0.1
    check "update: without the ${w#*:} one from the version before it is refused, with the command" 'refused "${w#*:} update test from v1.0.0: no green run for these files" && refused "gh workflow run ${w%:*}.yml --ref main -f tag=v1.0.0 -f sha=$(git rev-parse v1.0.0) -f update_to=1.0.1 -f manifest=$m"'
    good; app_run "${w%:*}.yml" "${w#*:} update test before release from v1.0.0 to v1.0.1, update manifest $m" failure 60; gate v1.0.1
    check "update: the newest ${w#*:} one counts" 'refused "${w#*:} update test from v1.0.0: no green run for these files (newest: completed failure 60)"'
    good; set_state ".runs[\"${w%:*}.yml\"] |= map(.display_title |= sub(\"$m\"; \"$early\"))"; gate v1.0.1
    check "update: a ${w#*:} one with another update manifest does not count" 'refused "${w#*:} update test from v1.0.0: no green run"'
    good; set_state ".runs[\"${w%:*}.yml\"] |= map(.display_title |= sub(\"release from\"; \"release (some steps) from\"))"; gate v1.0.1
    check "update: nor a ${w#*:} one of some steps" 'refused "${w#*:} update test from v1.0.0: no green run"'
    good; set_state ".runs[\"${w%:*}.yml\"] |= map(if (.display_title | contains(\"from v1.0.0\")) then .head_sha = \"$(git commit-tree -m x 'HEAD^{tree}')\" else . end)"; gate v1.0.1
    check "update: nor a ${w#*:} one on a commit that is not on main" 'refused "did not run on a commit of main"'
  done
  good; without macos-qa.yml "from v"; without linux-smoke.yml "from v"; set_state '.releases |= map(select(.tag_name != "v1.0.0"))'; gate v1.0.1
  check "update: not asked when no older version is out" '[[ $rc -eq 0 ]]'
  good; FAIL_READ="releases --paginate" gate v1.0.1
  check "update: when the versions cannot be listed, it is refused" 'refused "cannot list the released versions"'
  good; without macos-qa.yml "from v1.0.0"; set_state '(.releases[] | select(.tag_name == "v1.0.0") | .assets) = [] | .releases += [.releases[] | select(.tag_name == "v1.0.0") | .id = 0 | .tag_name = "v0.9.0" | .assets = [{name: "stable-update.json"}, {name: "stable-update.json.asc"}]]'; git push -q origin v1.0.0:refs/tags/v0.9.0; gate v1.0.1
  check "update: from the newest version that has an update manifest, and it says which was passed over" '[[ $rc -eq 0 ]] && grep -q "no update test from v1.0.0: the workflow did not publish it" "$work/out" && grep -q "macOS update test from v0.9.0" "$work/record.md"'
}

not_started_macos() { not_started macos-qa macOS linux-smoke Linux; }
not_started_linux() { not_started linux-smoke Linux macos-qa macOS; }
not_started_rules() { not_started; not_started_at_the_write; }
not_started() { # not_started [WORKFLOW SYSTEM WORKFLOW SYSTEM]: the test that waits and the other one. Without them, the rest
  local early published m w wf name owf oname st title
  early=$(early 1.0.1) published=$(sum "$work/1.0.1/dist/SHA256SUMS")
  m=$(sum "$work/1.0.1/feed/stable-update.json")
  offer() { echo "$1 update test before release from v1.0.0 to v1.0.1, update manifest $m"; } # SYSTEM
  idle() { # idle WORKFLOW TITLE STATUS ID [ATTEMPT]: a newer run that has not ended
    app_run "$1" "$2" success "$4"
    set_state ".runs[\"$1\"] |= map(if .id == $4 then .status = \"$3\" | .conclusion = null | .run_attempt = ${5:-1} else . end)"
  }
  if (($#)); then
    wf=$1.yml name=$2 owf=$3.yml oname=$4 title=$(offer "$2")
    for st in queued pending waiting requested; do
      good; without "$wf" "from v1.0.0"; idle "$wf" "$title" "$st" 60; gate v1.0.1
      check "not started: a $st $name one passes beside a green $oname one, and the record says that it had not run" \
        '[[ $rc -eq 0 ]] && grep -q "not run yet 60, out for" "$work/out" && grep -qxF "| $name update test from v1.0.0 | **had not run yet** when this version became the latest release: [60](https://github.com/o/r/actions/runs/60) |" "$work/record.md" && grep -q "^One of them had not run yet" "$work/record.md" && grep -q "^| $oname update test from v1.0.0 | \[1[45]\]" "$work/record.md"'
    done
    good; idle "$wf" "$title" queued 60; gate v1.0.1
    check "not started: a $name one after a green one too" '[[ $rc -eq 0 ]] && grep -q "had not run yet.*runs/60" "$work/record.md"'
    good; without "$wf" "from v1.0.0"; idle "$wf" "$title" queued 59; idle "$wf" "$title" pending 60; gate v1.0.1
    check "not started: nor does it matter when a $name one before it has not started either" '[[ $rc -eq 0 ]] && grep -q "had not run yet.*runs/60" "$work/record.md"'
    good; idle "$wf" "$title" in_progress 60; gate v1.0.1
    check "not started: a $name one that runs is waited for" 'refused "$name update test from v1.0.0: no green run for these files (newest: in_progress null 60)"'
    good; idle "$wf" "$title" queued 60 2; gate v1.0.1
    check "not started: nor does a $name one pass that somebody re-runs" 'refused "$name update test from v1.0.0: no green run for these files (newest: queued null 60)"'
    for st in failure cancelled; do
      good; app_run "$wf" "$title" "$st" 59; idle "$wf" "$title" queued 60; gate v1.0.1
      check "not started: a new $name one does not hide one before it that ended '$st'" 'refused "$name update test from v1.0.0: no green run for these files (newest: queued null 60)"'
      good; idle "$wf" "$title" queued 60; app_run "$owf" "$(offer "$oname")" "$st" 61; gate v1.0.1
      check "not started: a $name one does not pass when the $oname one ended '$st'" 'refused "$oname update test from v1.0.0: no green run for these files (newest: completed $st 61)"'
    done
    good; idle "$wf" "$title" in_progress 59; idle "$wf" "$title" queued 60; gate v1.0.1
    check "not started: nor does a $name one beside one that runs" 'refused "$name update test from v1.0.0: no green run"'
    good; idle "$wf" "$title" queued 60; without "$owf" "from v1.0.0"; gate v1.0.1
    check "not started: nor without any $oname one" 'refused "$oname update test from v1.0.0: no green run for these files (newest: none none none)"'
    good; idle "$wf" "$title" queued 60; set_state ".runs[\"$wf\"] |= map(if .id == 60 then .head_sha = \"$(git commit-tree -m x 'HEAD^{tree}')\" else . end)"; gate v1.0.1
    check "not started: nor a $name one on a commit that is not on main" 'refused "run 60 did not run on a commit of main"'
    return
  fi
  good; idle macos-qa.yml "$(offer macOS)" queued 60; idle linux-smoke.yml "$(offer Linux)" pending 61; gate v1.0.1
  check "not started: both is refused" 'refused "no update test from v1.0.0 has started yet (runs 60 61): one of them must be green"'
  for w in macos-qa:macOS rc-smoke:Windows linux-smoke:Linux; do
    tested_early; idle "${w%:*}.yml" "${w#*:} app test of v1.0.1, build 50, files $early" queued 60; gate v1.0.1
    check "not started: a ${w#*:} app test must be green" 'refused "${w#*:} app test: no green run for these files (newest: queued null 60)"'
  done
  tested_early; idle rc-smoke.yml "Windows start test of v1.0.1, SHA256SUMS $published" queued 60; gate v1.0.1
  check "not started: so must the Windows start test" 'refused "Windows start test: no green run for these files (newest: queued null 60)"'
  good; gate v1.0.1
  check "not started: with everything green the record says nothing of it" '[[ $rc -eq 0 ]] && ! grep -q "not run yet" "$work/record.md" "$work/out"'
}

not_started_at_the_write() {
  # The open test starts, fails or passes after the gate's look, right before the last one of promote.sh.
  local m at to
  m=$(sum "$work/1.0.1/feed/stable-update.json")
  opened() { good; without macos-qa.yml "from v1.0.0"; app_run macos-qa.yml "macOS update test before release from v1.0.0 to v1.0.1, update manifest $m" success 60; set_state '.runs["macos-qa.yml"] |= map(if .id == 60 then .status = "queued" | .conclusion = null | .run_attempt = 1 else . end)'; }
  opened; MEANWHILE_CALL=0 promote v1.0.1; at=$(($(cat "$FAKE/write-call") - 2))
  check "not started: the version is promoted, and its page says so" '[[ $rc -eq 0 && $(latest) == v1.0.1 ]] && rel v1.0.1 .body | grep -q "^| macOS update test from v1.0.0 | \*\*had not run yet\*\*"'
  for to in 'in_progress null' 'completed "failure"' 'completed "success"'; do
    opened; printf '%s\n' "jq '.runs[\"macos-qa.yml\"] |= map(if .id == 60 then .status = \"${to% *}\" | .conclusion = ${to#* } else . end)' '$FAKE/state.json' > '$FAKE/s' && mv '$FAKE/s' '$FAKE/state.json'" > "$FAKE/meanwhile"
    MEANWHILE_CALL=$at promote v1.0.1
    check "not started: when it is $to right before the promotion's write, nothing is written" 'refused "had not started, and did while the gate ran; run this again" && [[ -e "$FAKE/meanwhile-done" && $(latest) == v1.0.0 && $(state .writes) -eq 14 ]]'
  done
}

plan_from_build() {
  local e
  e=$(early 1.1.0)
  write() { set_state ".texts[\"500\"].body = \"$1\""; }
  good 1.1.0; write "Test plan passed: v1.0.0 to v1.1.0, build files $e"; gate v1.1.0 "$plan_url"
  check "plan: a result from before the signing counts for the published files" '[[ $rc -eq 0 ]] && grep -qxF "| Update of existing wallets | [passed]($plan_url) |" "$work/record.md"'
  good 1.1.0; write "Test plan passed: v1.0.0 to v1.1.0, build files $(early 1.0.1)"; gate v1.1.0 "$plan_url"
  check "plan: one for the files of another build does not" 'refused "does not have this line"'
  good 1.1.0; write "Test plan passed: v1.0.0 to v1.1.0, build files $(sum "$work/1.1.0/dist/SHA256SUMS")"; gate v1.1.0 "$plan_url"
  check "plan: nor one that names the published checksum as the build's" 'refused "does not have this line"'
  good 1.1.0; write "Test plan passed: v0.9.9 to v1.1.0, build files $e"; gate v1.1.0 "$plan_url"
  check "plan: nor one from another version" 'refused "does not have this line"'
  good 1.1.0; write "Not yet: Test plan passed: v1.0.0 to v1.1.0, build files $e"; gate v1.1.0 "$plan_url"
  check "plan: nor part of a line" 'refused "does not have this line"'
}

promotion_gate_rules() {
  for wf in ci nightly; do good; set_state ".runs[\"$wf.yml\"][0].conclusion = \"failure\""; gate v1.0.1; check "gate: a red $wf is refused" 'refused "$wf.yml is not green"'; done
  for l in release-hold release-blocker; do good; set_state ".issues[\"$l\"] = [{number: 12}]"; gate v1.0.1; check "gate: an open $l is refused" 'refused "$l issues: 12"'; done
  good; set_state '(.releases[] | select(.tag_name == "v1.0.1") | .assets[] | select(.name | endswith(".deb")) | .digest) = ("sha256:" + "0" * 64)'; gate v1.0.1
  check "gate: a file with another checksum than SHA256SUMS lists is refused" 'refused "another checksum"'
  good; set_state '(.releases[] | select(.tag_name == "v1.0.1") | .author.login) = "someone"'; gate v1.0.1
  check "gate: a release that the workflow did not publish is refused" 'refused "was not published by the workflow"'
  for f in stable-update.json stable-update.json.asc SHA256SUMS.asc; do
    good; id=$(rel v1.0.1 ".assets[] | select(.name == \"$f\") | .id"); echo other >> "$FAKE/asset-$id"; gate v1.0.1
    check "gate: another $f than the one the workflow verified is refused" 'refused "$f has no attestation"'
  done
  good; set_state '(.releases[] | select(.tag_name == "v1.0.1") | .immutable) = false'; gate v1.0.1
  check "gate: a release whose files could be replaced is refused" 'refused "is not immutable"'
  good; set_state '(.releases[] | select(.tag_name == "v1.0.1") | .assets) |= .[1:]'; gate v1.0.1
  check "gate: a missing file is refused" 'refused "exactly the 12 files"'
  good; set_state '.releases[0].tag_name = "v0.9.9"'; git push -q origin v1.0.0:refs/tags/v0.9.9; gate v0.9.9
  check "gate: a version older than Latest is refused" 'refused "v0.9.9 is older than the Latest release, v1.0.0"'
  fresh "$work/gh"; gate v7.0.0
  check "gate: a tag that does not exist is refused" 'refused "cannot fetch main and the tags v7.0.0"'
  fresh "$work/gh"; gate v1.0.1
  check "gate: a version that is not published is refused" 'refused "no published release"'
  gate v1.0.0
  check "gate: the Latest release itself is refused" 'refused "is the Latest release already"'
  good 1.1.0; gate v1.1.0 "$plan_url"
  check "gate: a changed stored format asks for no waiting time, and the record names it" '[[ $rc -eq 0 ]] && grep -qF "Stored wallet formats changed | since v1.0.0: rust/crates/dw-vault/src/file.rs FORMAT (compared with v1.0.0)" "$work/record.md" && grep -qF "Time as a pre-release | 0 h |" "$work/record.md"'
  s=$(sum "$work/1.1.0/dist/SHA256SUMS")
  good 1.1.0; gate v1.1.0
  check "plan: with a changed format and no result it is refused, with the formats, the plan and the line to write" \
    'refused "file.rs FORMAT" && refused "docs/release/CHECKLIST.md, section 7" && refused "Test plan passed: v1.0.0 to v1.1.0, SHA256SUMS $s"'
  good 1.1.0; gate v1.1.0 "$plan_url"
  check "plan: the record links the result" '[[ $rc -eq 0 ]] && grep -qxF "| Update of existing wallets | [passed]($plan_url) |" "$work/record.md"'
  good 1.1.0; set_state '.texts["9"] = .texts["500"] | del(.texts["500"])'; gate v1.1.0 https://github.com/o/r/issues/9
  check "plan: the text of an issue counts too" '[[ $rc -eq 0 ]]'
  for u in "https://github.com/other/r/issues/9#issuecomment-500" "https://github.com/o/r/pull/9" "https://github.com/o/r/issues/9#issuecomment-500/../../x" "o/r#9"; do
    good 1.1.0; gate v1.1.0 "$u"
    check "plan: $u is refused" 'refused "must be the address of an issue or a comment in o/r"'
  done
  good 1.1.0; set_state '.texts["500"].body |= gsub("to v1.1.0"; "to v1.1.1")'; gate v1.1.0 "$plan_url"
  check "plan: the result of another version is refused" 'refused "does not have this line: Test plan passed: v1.0.0 to v1.1.0"'
  good 1.1.0; set_state '.texts["500"].body |= gsub("SHA256SUMS [0-9a-f]{8}"; "SHA256SUMS 00000000")'; gate v1.1.0 "$plan_url"
  check "plan: the result for files with another checksum is refused" 'refused "does not have this line"'
  good 1.1.0; set_state '.texts["500"].body |= gsub("v1.0.0 to"; "v0.9.9 to")'; gate v1.1.0 "$plan_url"
  check "plan: the result of an update from another version is refused" 'refused "does not have this line"'
  good 1.1.0; set_state '.texts["500"].body |= gsub("Test plan passed"; "Not yet: Test plan passed")'; gate v1.1.0 "$plan_url"
  check "plan: the line only counts whole" 'refused "does not have this line"'
  good 1.1.0; set_state '.people.tester = "read"'; gate v1.1.0 "$plan_url"
  check "plan: the result of somebody who cannot write here is refused" 'refused "tester, who wrote --plan-result, cannot write to o/r"'
  good 1.1.0; FAIL_READ=collaborators/ gate v1.1.0 "$plan_url"
  check "plan: when GitHub does not say who may write, it is refused" 'refused "cannot tell whether tester"'
  good 1.1.0; FAIL_READ=issues/comments/500 gate v1.1.0 "$plan_url"
  check "plan: a result that cannot be read is refused" 'refused "cannot read --plan-result"'
  good 1.1.0; run ci/release/promote.sh v1.1.0 --repo o/r
  check "plan: nothing is promoted without it" 'refused "stays a pre-release" && [[ $(latest) == v1.0.0 && $(rel v1.1.0 .prerelease) == true ]]'
  good 1.0.1; gate v1.0.1
  check "gate: without a changed format the record says so, and no plan is asked for" '[[ $rc -eq 0 ]] && grep -qF "Update of existing wallets | not needed |" "$work/record.md" && grep -qF "changed | no (compared with v1.0.0)" "$work/record.md"'
  # Copies of a version that was taken back stay installed.
  good 1.1.0; promote --take-back v1.0.0 --reason "It loses the draft of a payment."; gate v1.1.0 "$plan_url"
  check "gate: with nothing Latest, a changed format counts from the version that was taken back" '[[ $rc -eq 0 ]] && grep -qF "changed | since v1.0.0: rust" "$work/record.md" && grep -qF "(compared with v1.0.0 (taken back))" "$work/record.md"'
  good 1.1.0; promote --take-back v1.0.0 --reason "It loses the draft of a payment."; set_state '(.releases[] | select(.tag_name == "v1.0.0") | .body) |= "A line by hand.\n\n" + .'; gate v1.1.0 "$plan_url"
  check "gate: also when somebody wrote a line above its warning" '[[ $rc -eq 0 ]] && grep -qF "changed | since v1.0.0: rust" "$work/record.md"'
  good 1.1.0; git tag v1.0.5 v1.1.0; git push -q origin v1.0.5
  set_state '.releases += [{id: 5, tag_name: "v1.0.5", draft: false, prerelease: true, body: "<!-- taken-back -->\nx\n<!-- /taken-back -->\n", assets: []}]'; gate v1.1.0 "$plan_url"
  check "gate: Latest counts beside a newer version that was taken back, and the record names both" '[[ $rc -eq 0 ]] && grep -qF "changed | since v1.0.0: rust" "$work/record.md" && grep -qF "(compared with v1.0.0, v1.0.5 (taken back))" "$work/record.md"'
  good 1.0.1; set_state '.releases |= map(select(.tag_name != "v1.0.0"))'; gate v1.0.1
  check "gate: a first version has nothing to compare with, and the record says so" '[[ $rc -eq 0 ]] && grep -qF "changed | nothing to compare with |" "$work/record.md"'

}

promoting() {
  fresh "$work/gh"; publish 1.0.1; promote v1.0.1
  check "promote: refuses when the gate does, and writes nothing" 'refused "stays a pre-release" && [[ $(state .writes) -eq 14 && $(latest) == v1.0.0 ]]'
  good; promote v1.0.1
  check "promote: one write makes it Latest" '[[ $rc -eq 0 && $(state .writes) -eq 15 && $(latest) == v1.0.1 && $(rel v1.0.1 .prerelease) == false ]]'
  check "promote: the page has the gate's record and no notice of a test any more" \
    '! rel v1.0.1 .body | grep -q "under test" && rel v1.0.1 .body | grep -q "What is new" && rel v1.0.1 .body | grep -q "actions/runs/13)"'
  promote v1.0.1
  check "promote: again changes nothing" '[[ $rc -eq 0 && $(state .writes) -eq 15 ]]'
  publish 1.0.1
  check "publish: a repeated run leaves a promoted release alone" '[[ $rc -eq 0 && $(state .writes) -eq 15 && $(latest) == v1.0.1 ]]'
  good; FAIL_AT=15 FAIL=after promote v1.0.1; first=$rc; promote v1.0.1
  check "promote: an answer that got lost; running it again confirms" '[[ $first -ne 0 && $rc -eq 0 && $(state .writes) -eq 15 && $(latest) == v1.0.1 ]]'
  good; echo '# edited' >> ci/release/promotion-gate.sh; promote v1.0.1; git checkout -q ci/release
  check "promote: an edited gate is refused" 'refused "differs from main" && [[ $(latest) == v1.0.0 ]]'
  for d in ci/release docs /; do
    good; printf '#!/bin/sh\necho x > "$6"\n' > ci/release/promotion-gate.sh
    script=$PWD/ci/release/promote.sh
    rc=0; (cd "$d" && "$script" v1.0.1 --repo o/r) > "$work/out" 2>&1 || rc=$?
    git checkout -q ci/release
    check "promote: also when it is called from $d" 'refused "differs from main" && [[ $(latest) == v1.0.0 ]]'
  done
  good; rc=0; (cd docs && ../ci/release/promotion-gate.sh --tag v1.0.1 --repo o/r --record ../rec.md) > "$work/out" 2>&1 || rc=$?
  check "gate: can be called from another directory, the record too" '[[ $rc -eq 0 && -s rec.md ]]'; rm -f rec.md
  good; FAIL_READ=releases/latest promote v1.0.1
  check "promote: a Latest release that cannot be read is no answer" 'refused "cannot read the Latest release" && [[ $(state .writes) -eq 14 ]]'

  # Somebody presses the button on GitHub instead.
  good; set_state '(.releases[0].prerelease) = false | .latest = .releases[0].id'; promote v1.0.1
  check "promote: a version made Latest by hand is no success, and the answer says how to take it back" \
    'refused "v1.0.1 is a full release, but its page or title says '"'under-test'"': somebody made it" && grep -q -- "--take-back v1.0.1" "$work/out" && [[ $(state .writes) -eq 14 ]]'
  publish 1.0.1 prepare
  check "publish: nor does publishing again take it for finished" 'refused "published it by hand"'
  FAIL_READ='.body // ""' publish 1.0.1
  check "publish: nor when its page cannot be read" 'refused "cannot read the page of release"'
  promote --take-back v1.0.1 --reason "It was released before its tests."
  check "take back: puts the version before it back" '[[ $rc -eq 0 && $(latest) == v1.0.0 ]]'

}

taking_back() {
  good; promote v1.0.1; promote --take-back v1.0.1 --reason "$bad"
  check "take back: v1.0.0 is Latest again, v1.0.1 a pre-release" '[[ $rc -eq 0 && $(latest) == v1.0.0 && $(rel v1.0.1 .prerelease) == true && $(rel v1.0.0 .prerelease) == false ]]'
  check "take back: its page starts with the warning, the reason and the version to use" 'rel v1.0.1 .body | head -n 4 | tr "\n" " " | grep -q "Do not use v1.0.1: it was taken back.\*\* $bad .*Use \[v1.0.0\]"'
  n=$(state .writes); promote --take-back v1.0.1 --reason "$bad"
  check "take back: again keeps the one warning" '[[ $rc -eq 0 && $(rel v1.0.1 .body | grep -c "^<!-- taken-back -->") -eq 1 && $(latest) == v1.0.0 ]]'
  promote v1.0.1
  check "take back: it can never be promoted again" 'refused "is '"'taken-back'"'" && [[ $(latest) == v1.0.0 ]]'
  for w in 16 17; do for m in before after; do
    good; promote v1.0.1; late_old; FAIL_AT=$w FAIL=$m promote --take-back v1.0.1 --reason "$bad"; first=$rc; promote --take-back v1.0.1 --reason "$bad"
    check "take back: write $w breaks ($m); running it again finishes" '[[ $first -ne 0 && $rc -eq 0 && $(latest) == v1.0.0 && $(rel v1.0.1 .prerelease) == true ]]'
  done; done
  good; promote --take-back v1.0.1 --reason "$bad"
  check "take back: a version whose tests failed gets the warning too, and was never Latest" '[[ $rc -eq 0 ]] && never_latest v1.0.1 && rel v1.0.1 .body | grep -q "Do not use" && ! rel v1.0.1 .body | grep -q "under test"'
  good; promote v1.0.1; publish 1.1.0; tested 1.1.0; promote v1.1.0; promote --take-back v1.0.1 --reason "$bad"
  check "take back: an old version leaves a newer Latest alone" '[[ $rc -eq 0 && $(latest) == v1.1.0 && $(rel v1.0.1 .prerelease) == true ]]'
  good; set_state '(.releases[] | select(.tag_name == "v1.0.1") | .body) |= . + ("line\n" * 24600)'; promote --take-back v1.0.1 --reason "$(printf 'x@%.0s' $(seq 1000))"
  check "take back: a very long reason on a long page still fits, and leaves no comment open" \
    '[[ $rc -eq 0 && $(rel v1.0.1 .body | grep -o "<!--" | wc -l) -eq $(rel v1.0.1 .body | grep -o -- "-->" | wc -l) ]]'
  good; promote v1.0.1; promote --take-back v1.0.1 --reason "bad"
  check "take back: needs a reason users can read" 'refused "--reason must tell users" && [[ $(latest) == v1.0.1 ]]'
  fresh "$work/gh"; promote --take-back v1.0.0 --reason "$bad"
  check "take back: the only release goes too, with its warning, and nothing is Latest" \
    '[[ $rc -eq 0 && $(rel v1.0.0 .prerelease) == true && $(tail -n 1 "$FAKE/history") == none ]] && rel v1.0.0 .body | grep -q "Do not use v1.0.0" && grep -q "nothing is Latest" "$work/out"'
  promote --take-back v1.0.0 --reason "$bad"
  check "take back: and again changes nothing" '[[ $rc -eq 0 && $(state .writes) -eq 1 ]]'
  good; promote v1.0.1; publish 1.1.0; tested 1.1.0; promote v1.1.0; FAIL_READ=releases/latest promote --take-back v1.0.1 --reason "$bad"
  check "take back: a failed read never moves Latest backwards" 'refused "cannot read the Latest release" && [[ $(latest) == v1.1.0 ]]'
  # A full release that never passed its gate counts nowhere.
  good; promote v1.0.1; publish 1.1.0; tested 1.1.0; promote v1.1.0
  set_state '(.releases[] | select(.tag_name == "v1.0.1") | .body) = "<!-- under-test -->\nx\n<!-- /under-test -->\n"'; promote --take-back v1.1.0 --reason "$bad"
  check "take back: a version before it that somebody released by hand is passed over, and named" \
    '[[ $rc -eq 0 && $(latest) == v1.0.0 ]] && grep -q "v1.0.1 does not count" "$work/out" && rel v1.1.0 .body | grep -q "Use \[v1.0.0\]"'
  good; promote v1.0.1; set_state '.releases += [{id: 77, tag_name: "v1.0.5", draft: false, prerelease: false, body: "<!-- under-test -->\nx\n<!-- /under-test -->\n", assets: [], author: {login: "x"}}] | .latest = 77'; promote --take-back v1.0.0 --reason "$bad"
  check "take back: when such a version is Latest, the newest one that passed its gate takes its place" \
    '[[ $rc -eq 0 && $(latest) == v1.0.1 ]] && grep -q "v1.0.5 does not count" "$work/out"'

}

two_at_once() {
  # Two people at once. The other one's work happens right before write N of this one.
  two() { # v1.0.1 is tested and v1.1.0 is too
    good; publish 1.1.0; tested 1.1.0
    n=$(state .writes)
  }
  other() { printf '%s\n' "cd '$PWD'" "unset MEANWHILE; ci/release/promote.sh $* --repo o/r > '$FAKE/other.log' 2>&1" > "$FAKE/meanwhile"; }
  two; other "v1.1.0 --plan-result $plan_url"; MEANWHILE=$((n + 1)) promote v1.0.1
  check "two at once: a newer version that came out in between ends as Latest" \
    '[[ $rc -eq 0 && -e "$FAKE/meanwhile-done" && $(latest) == v1.1.0 && $(rel v1.0.1 .prerelease) == false ]] && grep -q "v1.1.0 is Latest" "$work/out"'
  two; promote v1.0.1; late_old; other "v1.1.0 --plan-result $plan_url"; MEANWHILE=$((n + 3)) promote --take-back v1.0.1 --reason "$bad"
  check "two at once: also when the older one is being taken back" '[[ $rc -eq 0 && -e "$FAKE/meanwhile-done" && $(latest) == v1.1.0 && $(rel v1.0.1 .prerelease) == true ]]'
  # Right before the write is after the last check: the formats of v1.1.0 were compared with v1.0.0 alone.
  two; other v1.0.1; MEANWHILE=$((n + 1)) promote v1.1.0
  check "two at once: a version before it that came out right before the write puts it under test again" \
    '[[ -e "$FAKE/meanwhile-done" && $(latest) == v1.0.1 && $(rel v1.1.0 .prerelease) == true ]] && refused "from '"'newest v1.0.0, taken back nothing' to 'newest v1.0.1, taken back nothing'"' while this promoted it" && rel v1.1.0 .body | grep -q "Pre-release under test" && ! rel v1.1.0 .body | grep -q "promotion-record"'
  promote v1.1.0
  check "two at once: and running it again compares with that one and promotes" '[[ $rc -eq 0 && $(latest) == v1.1.0 ]] && rel v1.1.0 .body | grep -qF "(compared with v1.0.1)"'
  back_right_before() { two; promote v1.0.1; n=$(state .writes); other --take-back v1.0.1 --reason "'$bad'"; }
  back_right_before; MEANWHILE=$((n + 1)) promote v1.1.0
  check "two at once: so does Latest that was taken back right before the write" \
    '[[ -e "$FAKE/meanwhile-done" && $(latest) == v1.0.0 && $(rel v1.1.0 .prerelease) == true && $(rel v1.0.1 .prerelease) == true ]] && refused "to '"'newest v1.0.0, taken back v1.0.1'"' while this promoted it"'
  promote v1.1.0
  check "two at once: and running it again promotes" '[[ $rc -eq 0 && $(latest) == v1.1.0 ]]'
  for m in before after; do
    back_right_before; w=$n; (unset FAIL_AT; MEANWHILE=$((n + 1)) promote v1.1.0; state .writes > "$work/last"); last=$(cat "$work/last")
    back_right_before; MEANWHILE=$((n + 1)) FAIL_AT=$last FAIL=$m promote v1.1.0
    check "two at once: also when the last write of that is answered with an error ($m)" '[[ $rc -ne 0 && $(latest) == v1.0.0 && $(rel v1.1.0 .prerelease) == true ]]'
  done
  good; MEANWHILE_CALL=0 promote v1.0.1; at=$(cat "$FAKE/write-call")
  good; MEANWHILE_CALL=9999 FAIL_READ="releases --paginate" FAIL_FROM=$((at + 1)) promote v1.0.1
  check "two at once: when nobody can tell whether another version changed, it is under test again" \
    '[[ $rc -ne 0 && $(latest) == v1.0.0 && $(rel v1.0.1 .prerelease) == true ]] && rel v1.0.1 .body | grep -q "Pre-release under test"'
  two; MEANWHILE_CALL=0 promote v1.1.0; at=$(cat "$FAKE/write-call")
  for old in 1 2 5; do # v1.0.1 came out, and GitHub still answers from before that
    two; echo "cp '$FAKE/state.json' '$FAKE/before.json'; echo $old > '$FAKE/stale-reads'; jq '(.releases[] | select(.tag_name == \"v1.0.1\")) |= (.prerelease = false | .body = \"\")' '$FAKE/before.json' > '$FAKE/state.json'" > "$FAKE/meanwhile"
    MEANWHILE_CALL=$((at + 1)) STALE=0 promote v1.1.0
    check "two at once: $old old answers do not hide a version that came out right before the write" \
      '[[ -e "$FAKE/meanwhile-done" && $rc -ne 0 && $(latest) == v1.0.1 && $(rel v1.1.0 .prerelease) == true ]] && refused "to '"'newest v1.0.1"'"'
  done
  two; promote v1.0.1; promote v1.1.0; set_state '.latest = (.releases[] | select(.tag_name == "v1.0.1") | .id)'; promote v1.1.0
  check "repair: a released version is made Latest again when an older one is" '[[ $rc -eq 0 && $(latest) == v1.1.0 ]]'
  set_state '.latest = (.releases[] | select(.tag_name == "v1.0.1") | .id) | .issues["release-hold"] = [{number: 5}]'; promote v1.1.0
  check "repair: but not while there is a hold" 'refused "release-hold issues: 5" && [[ $(latest) == v1.0.1 ]]'
}

# A version is taken back while it is being promoted: whoever was first, the warning stays.
undone() { [[ -e "$FAKE/meanwhile-done" && $(latest) == v1.0.0 && $(rel v1.0.1 .prerelease) == true ]] && rel v1.0.1 .body | grep -q "Do not use v1.0.1"; }
taken_back_meanwhile() {
  good; MEANWHILE_CALL=0 promote v1.0.1
  at=$(cat "$FAKE/write-call") calls=$(cat "$FAKE/calls")
  for ((c = at - 4; c <= calls; c++)); do
    good; printf '%s\n' "cd '$PWD'" "unset MEANWHILE_CALL; ci/release/promote.sh --take-back v1.0.1 --reason '$bad' --repo o/r > '$FAKE/other.log' 2>&1" > "$FAKE/meanwhile"
    MEANWHILE_CALL=$c promote v1.0.1
    check "taken back during a promotion, at call $c, with its write at call $at: it stays taken back" 'undone && { ((c > at)) || [[ $rc -eq 1 ]]; } && { ((c >= at)) || refused "its page is '"'taken-back'"' now"; } && { ((c != at)) || refused "was taken back while this promoted it"; } && [[ "$(rel v1.0.1 .name)" == "DashPay Desktop 1.0.1 (taken back)" ]]'
  done
}

taken_back_at_the_write() {
  # The worst moment: the take-back is done right before the promotion's write, which then makes the version Latest.
  good; MEANWHILE_CALL=0 promote v1.0.1; at=$(cat "$FAKE/write-call")
  back_at_write() { # back_at_write [VAR=VALUE...]
    good; printf '%s\n' "cd '$PWD'" "unset MEANWHILE_CALL STALE FAIL_AT FAIL FAIL_READ; ci/release/promote.sh --take-back v1.0.1 --reason '$bad' --repo o/r > '$FAKE/other.log' 2>&1" > "$FAKE/meanwhile"
    run env MEANWHILE_CALL="$at" "$@" ci/release/promote.sh v1.0.1 --repo o/r
  }
  for old in 1 3 7 12; do
    back_at_write STALE="$old"
    check "taken back at the promotion's write, with $old old answers after it: it stays taken back" '[[ $rc -eq 1 ]] && undone'
  done
  for mode in before after; do
    back_at_write FAIL_AT=17 FAIL="$mode"
    check "taken back at the promotion's write, and the write that repairs it is answered with an error ($mode): tried again" '[[ $rc -eq 1 ]] && undone'
  done
  back_at_write FAIL_AT=16 FAIL=after
  check "taken back at the promotion's write, which is answered with an error although it was done: it stays taken back" '[[ $rc -eq 1 ]] && undone'
  for what in releases/tags releases/latest "releases --paginate"; do
    back_at_write FAIL_READ="$what" FAIL_FROM=$((at + 1))
    check "taken back at the promotion's write, and no $what can be read after it: it is withdrawn all the same" '[[ $rc -eq 1 ]] && undone'
  done
}

promoted_meanwhile() {
  good; promote v1.0.1; page=$(rel v1.0.1 .body)
  good; MEANWHILE_CALL=0 promote --take-back v1.0.1 --reason "$bad"
  at=$(cat "$FAKE/write-call") calls=$(cat "$FAKE/calls")
  for ((c = at + 1; c <= calls; c++)); do
    good; jq -n --arg body "$page" '{prerelease: false, make_latest: "true", body: $body}' > "$FAKE/late.json"
    echo "unset MEANWHILE_CALL; gh api -X PATCH repos/o/r/releases/$(rel v1.0.1 .id) --input '$FAKE/late.json' --silent" > "$FAKE/meanwhile"
    MEANWHILE_CALL=$c promote --take-back v1.0.1 --reason "$bad"
    check "a promotion's late write goes over a take-back, $((c - at)) calls after it: it is taken back again" '[[ $rc -eq 0 ]] && undone'
  done
  for old in 1 2; do # that write right before the first of the three checks, which GitHub then answers from before it
    good; jq -n --arg body "$page" '{prerelease: false, make_latest: "true", body: $body}' > "$FAKE/late.json"
    echo "unset MEANWHILE_CALL STALE; cp '$FAKE/state.json' '$FAKE/before.json'; gh api -X PATCH repos/o/r/releases/$(rel v1.0.1 .id) --input '$FAKE/late.json' --silent; echo $old > '$FAKE/stale-reads'" > "$FAKE/meanwhile"
    MEANWHILE_CALL=$((calls - 2)) STALE=0 promote --take-back v1.0.1 --reason "$bad"
    check "a promotion's late write goes over a take-back, and $old old answers hide it: it is taken back again" '[[ $rc -eq 0 ]] && undone'
  done
}

old_answers() {
  # GitHub answers from before a write for a moment.
  for old in 1 2 3; do
    good; late_old; STALE=$old promote v1.0.1
    check "old answers: $old after each write, and a promotion ends right" '[[ $rc -eq 0 && $(latest) == v1.0.1 ]]'
    STALE=$old promote --take-back v1.0.1 --reason "$bad"
    check "old answers: $old after each write, and a take-back ends right" '[[ $rc -eq 0 && $(latest) == v1.0.0 && $(rel v1.0.1 .prerelease) == true ]]'
  done
  for old in 1 3 5; do
    good; publish 1.1.0; tested 1.1.0
    n=$(state .writes); printf '%s\n' "cd '$PWD'" "unset MEANWHILE STALE; ci/release/promote.sh v1.1.0 --plan-result '$plan_url' --repo o/r > '$FAKE/other.log' 2>&1" > "$FAKE/meanwhile"
    MEANWHILE=$((n + 1)) STALE=$old promote v1.0.1
    check "old answers: $old of them while a second person promotes a newer version, which ends as Latest" '[[ $rc -eq 0 && -e "$FAKE/meanwhile-done" && $(latest) == v1.1.0 ]]'
  done
  for old in 1 2 3 4; do # from the list of releases on, which is call 3 for a released version
    good; STALE=0 promote v1.0.1; rm -f "$FAKE/calls"; n=$(state .writes); echo "echo $old > '$FAKE/stale-reads'" > "$FAKE/meanwhile"
    MEANWHILE_CALL=3 STALE=0 promote v1.0.1
    check "old answers: $old of them for a second person who promotes the same version again, and nothing changes" \
      '[[ $rc -eq 0 && -e "$FAKE/meanwhile-done" && $(latest) == v1.0.1 && $(state .writes) -eq $n ]]'
  done
  for old in 1 2 3 4; do # from the list of releases on, which is call 5 when another version is Latest
    good; publish 1.1.0; tested 1.1.0
    promote v1.0.1; STALE=0 promote v1.1.0; echo "echo $old > '$FAKE/stale-reads'" > "$FAKE/meanwhile"; MEANWHILE_CALL=5 STALE=0 promote v1.0.1
    check "old answers: $old of them right after a newer version came out, and calling it for the older one leaves Latest alone" \
      '[[ $rc -eq 0 && -e "$FAKE/meanwhile-done" && $(latest) == v1.1.0 ]]'
  done
  good; STALE=99 promote v1.0.1
  check "old answers: when they do not stop, it says so and leaves the promoted version" 'refused "does not show it yet" && [[ $(latest) == v1.0.1 ]]'
}

not_released() {
  # Full releases that are not to become Latest, and pages that cannot be read.
  good; promote v1.0.1; set_state '.releases += [{id: 77, tag_name: "v1.0.5", draft: false, prerelease: false, body: "", assets: [{name: "x"}], author: {login: "github-actions[bot]"}}]'; promote v1.0.1
  check "repair: an unsigned release without an update manifest never becomes Latest" '[[ $rc -eq 0 && $(latest) == v1.0.1 ]] && grep -q "v1.0.5 does not count: the workflow did not publish it with a signed update manifest" "$work/out"'
  mkdir -p "$work/broken"; printf '#!/bin/sh\ncase "$*" in *" state") exit 1 ;; esac\nexec "%s" "$@"\n' "$(python3 -I -c 'import sys; print(sys.executable)')" > "$work/broken/python3"; chmod +x "$work/broken/python3"
  n=$(state .writes); PATH="$work/broken:$PATH" promote v1.0.1
  check "repair: a page that cannot be read is no reason to call for a take-back" 'refused "cannot tell what the page of v1.0.1 says" && ! grep -q -- "--take-back" "$work/out" && [[ $(state .writes) -eq $n ]]'

  good; printf '%s\n' '#!/usr/bin/env bash' '"$(dirname "$0")/real-gate.sh" "$@" || exit 1' 'jq ".issues[\"release-hold\"] = [{number: 6}]" "$FAKE/state.json" > "$FAKE/s" && mv "$FAKE/s" "$FAKE/state.json"' > "$work/gate"
  git mv ci/release/promotion-gate.sh ci/release/real-gate.sh; cp "$work/gate" ci/release/promotion-gate.sh; chmod +x ci/release/promotion-gate.sh; git add ci/release; git commit -q -m gate; git push -q origin main
  promote v1.0.1
  git revert --no-edit HEAD > /dev/null && git push -q origin main
  check "promote: a hold opened while the gate ran is seen before the write" 'refused "release-hold issues: 6" && [[ $(latest) == v1.0.0 && $(state .writes) -eq 14 ]]'
  # Latest is taken back after the gate compared the formats with it.
  good; promote v1.0.1; publish 1.1.0; tested 1.1.0; n=$(state .writes)
  MEANWHILE_CALL=0 run ci/release/promotion-gate.sh --tag v1.1.0 --plan-result "$plan_url" --repo o/r; at=$(($(cat "$FAKE/calls") + 3)); rm -f "$FAKE/calls"
  printf '%s\n' "cd '$PWD'" "unset MEANWHILE_CALL; ci/release/promote.sh --take-back v1.0.1 --reason '$bad' --repo o/r > '$FAKE/other.log' 2>&1" > "$FAKE/meanwhile"
  MEANWHILE_CALL=$((at + 1)) promote v1.1.0
  check "promote: Latest changed while the gate ran, so the formats were compared with another version" \
    'refused "changed from '"'Latest v1.0.1, taken back nothing' to 'Latest v1.0.0, taken back v1.0.1'"' while the gate ran" && [[ -e "$FAKE/meanwhile-done" && $(latest) == v1.0.0 ]]'
  promote v1.1.0
  check "promote: run again, it goes through" '[[ $rc -eq 0 && $(latest) == v1.1.0 ]]'
  # A version comes out and is taken back while the gate runs: Latest is the same before and after.
  good; publish 1.1.0; tested 1.1.0
  printf '%s\n' "cd '$PWD'" "unset MEANWHILE_CALL; { ci/release/promote.sh v1.0.1 --repo o/r && ci/release/promote.sh --take-back v1.0.1 --reason '$bad' --repo o/r; } > '$FAKE/other.log' 2>&1" > "$FAKE/meanwhile"
  MEANWHILE_CALL=8 promote v1.1.0
  check "promote: a version that came out and was taken back meanwhile may be installed, so its formats count" \
    'refused "taken back v1.0.1'"'"' while the gate ran" && [[ -e "$FAKE/meanwhile-done" && $(latest) == v1.0.0 ]]'

}

taking_back_pages() {
  good; promote v1.0.1; set_state '(.releases[] | select(.tag_name == "v1.0.1") | .body) |= . + ("line\n" * 24600)'; promote --take-back v1.0.1 --reason "$bad"
  check "take back: a page that is too long is cut, not refused" \
    '[[ $rc -eq 0 && $(latest) == v1.0.0 && $(rel v1.0.1 ".body | length") -lt 125000 && $(rel v1.0.1 .body) == *"Do not use v1.0.1"*"(The end of this page was cut"* ]]'

}

for v in 1.0.1 1.1.0; do
  (fresh "$base/published-$v"; publish "$v"; tested "$v"; [[ $rc -eq 0 ]] || { cat "$FAKE/log" >&2; exit 1; }) &
done
wait
group() { # group NAME: its cases in a copy of the repository
  work=$base/$1
  mkdir "$work" && cp -R "$base/repo" "$work/repo" && cp -R "$base/origin" "$work/origin" && ln -s "$base/1.0.1" "$base/1.1.0" "$work/"
  cd "$work/repo"
  git remote set-url origin "$work/origin"
  "$1"
  exit "$fail"
}
pids=()
groups=(publishing publishing_faults promotion_gate early_tests signed_tests not_started_macos not_started_linux not_started_rules plan_from_build promotion_gate_rules promoting taking_back two_at_once taken_back_meanwhile taken_back_at_the_write promoted_meanwhile old_answers not_released taking_back_pages)
((!$#)) || groups=("$@") # name one or more to run only those
for g in "${groups[@]}"; do
  (group "$g") > "$base/$g.out" 2>&1 &
  pids+=($!)
done
for p in "${pids[@]}"; do wait "$p" || fail=1; done
for g in "${groups[@]}"; do cat "$base/$g.out"; done

# --- the workflow gives each step what the script asks for: this test's own environment would hide a missing variable
run python3 -I - "$root/.github/workflows/release-publish-signed.yml" <<'PY'
import re, sys
steps = re.split(r"(?m)^      - ", open(sys.argv[1]).read())
for mode in ("prepare", "publish"):
    step = [s for s in steps if f"ci/github/release-publish.sh {mode}\n" in s]
    assert len(step) == 1, mode
    given = set(re.findall(r"(?m)^          ([A-Z_]+):", step[0]))
    missing = {"DIST", "FEED", "SIGNED_MANIFEST", "OUT", "DW_SIGNED_DISPATCH", "DW_SIGNING_REQUIRED", "DW_UNDER_TEST", "GH_TOKEN"} - given
    assert not missing, f"{mode} lacks {missing}"
PY
check "release-publish-signed.yml: prepare and publish get every variable, the token included" '[[ $rc -eq 0 ]]'

# --- the signing job, before the gate and right before the key: only the approved commit
run python3 -I - "$root/.github/workflows/release-sign-stable.yml" "$base" <<'PY'
import re, sys, textwrap
steps = re.split(r"(?m)^      - ", open(sys.argv[1]).read())
same = [s for s in steps if '"$now" == "$TAG_SHA"' in s]
assert len(same) == 2
for i, step in enumerate(same):
    open(f"{sys.argv[2]}/same-{i}.sh", "w").write("set -euo pipefail\n" + textwrap.dedent(step.split("run: |\n")[1]))
PY
same() { # same STEP: that step for v1.0.1, approved at the commit it named at first
  (cd "$base/repo" && TAG=v1.0.1 TAG_SHA=$approved GITHUB_ENV=/dev/null bash "$base/same-$1.sh")
}
approved=$(git -C "$base/repo" rev-parse "v1.0.1^{commit}")
for i in 0 1; do
  run same "$i"
  check "signing: step $((i + 1)) of 2 passes while the tag names the approved commit" '[[ $rc -eq 0 ]]'
done
git -C "$base/repo" push -q -f origin v1.1.0:refs/tags/v1.0.1
for i in 0 1; do
  run same "$i"
  check "signing: step $((i + 1)) of 2 refuses when the tag has moved" 'refused "but $approved was approved"'
done
git -C "$base/repo" push -q -f origin "$approved:refs/tags/v1.0.1"
git -C "$base/repo" tag -f v1.0.1 "$approved" > /dev/null # the steps fetched the moved one

# --- a format of the phone apps alone holds no desktop release
phone_change() { # in a copy of the repository, so that the groups above are done with it
  cd "$base/repo"
  vault 1
  mkdir -p rust/crates/dw-app/src
  echo 'const SEAL_VERSION: u8 = 1;' > rust/crates/dw-app/src/pin_unlock.rs && save four
  echo 'const SEAL_VERSION: u8 = 2;' > rust/crates/dw-app/src/pin_unlock.rs && save five
  ci/release/stored-formats.sh changed HEAD~1 HEAD "$@"
}
# The cases below change this copy's history; the groups are done with it.
formats() { # formats OLD NEW: in the small repository
  (cd "$base/repo" && ci/release/stored-formats.sh changed "$@")
}
here=$base/repo/ci/release/stored-formats.txt
cp "$here" "$base/list"
run formats v1.0.0 v1.0.1
check "stored formats: nothing changed" '[[ $rc -eq 0 && ! -s "$work/out" ]]'
sed -i.bak 's/file.rs FORMAT/moved.rs FORMAT/' "$here"; run formats v1.0.0 v1.1.0
check "stored formats: a constant that main has moved since still counts at its old place" '[[ $rc -eq 0 ]] && grep -qx "rust/crates/dw-vault/src/file.rs FORMAT" "$work/out"'
: > "$here"; run formats v1.0.0 v1.0.1
check "stored formats: an empty list is no answer" 'refused "is empty"'
rm "$here"; run formats v1.0.0 v1.0.1
check "stored formats: nor is a missing one" 'refused "cannot read"'
cp "$base/list" "$here"
(cd "$base/repo" && vault 1 Refunded && save "a status" && git rm -q --cached ci/release/stored-formats.txt && git commit -q -m "no list" && git reset -q --hard HEAD)
cp "$base/list" "$here"; run formats v1.0.1 main~1
check "stored formats: a new variant of a stored enum counts" '[[ $rc -eq 0 ]] && grep -qx "rust/crates/dw-vault/src/file.rs type:Stored" "$work/out"'
mkdir "$base/cannot"; printf '#!/bin/sh\n[ "$1 $4" != "ls-tree ci/release/stored-formats.txt" ] || [ "$2" != "%s" ] || exit 128\nexec "%s" "$@"\n' "$(git -C "$base/repo" rev-parse "v1.0.1^{commit}")" "$(command -v git)" > "$base/cannot/git"; chmod +x "$base/cannot/git"
PATH="$base/cannot:$PATH" run formats v1.0.1 main~1
check "stored formats: a list that cannot be looked for is not a missing one" 'refused "cannot look for ci/release/stored-formats.txt"'
run formats v1.0.1 main
check "stored formats: a version without a list is refused" 'refused "has no ci/release/stored-formats.txt"'
echo 'rust/crates/dw-vault/src/gone.rs FORMAT' >> "$here"; run formats v1.0.0 v1.0.1
check "stored formats: a name that only main knows does not stop an older version, and is named" \
  '[[ $rc -eq 0 && "$(cat "$work/out")" == "stored-formats: ignored, because only the list here names it"*": rust/crates/dw-vault/src/gone.rs FORMAT" ]]'
for mark in - phone; do
  sed "s/^\(.*file.rs FORMAT\)\$/$mark \1/" "$base/list" > "$here"; run formats v1.0.0 v1.1.0
  check "stored formats: '$mark' on main does not switch off what the version's own list calls stored" \
    '[[ $rc -eq 0 ]] && grep -qx "rust/crates/dw-vault/src/file.rs FORMAT" "$work/out" && grep -q "the lists disagree about this one, .*: rust/crates/dw-vault/src/file.rs FORMAT" "$work/out"'
done
cp "$base/list" "$here"; echo 'rust/crates/dw-vault/src/gone.rs FORMAT' >> "$here"
(cd "$base/repo" && git add ci/release && git commit -q -m "a wrong list"); run formats v1.0.0 main
check "stored formats: but a name in the version's own list must exist" 'refused "the list names rust/crates/dw-vault/src/gone.rs FORMAT, but neither"'
(cd "$base/repo" && cp "$base/list" ci/release/stored-formats.txt && echo 'phone rust/crates/dw-app/src/pin_unlock.rs SEAL_VERSION' >> ci/release/stored-formats.txt)
# definition: what it reads of a type, in every shape
shape() { # shape TEXT: that text as the stored file of two commits, the second with `last` renamed to `other`
  (cd "$base/repo" && printf '%s\n' 'const FORMAT: u32 = 1;' "$1" > rust/crates/dw-vault/src/file.rs && save shape && sed -i.bak 's/last/other/' rust/crates/dw-vault/src/file.rs && rm rust/crates/dw-vault/src/file.rs.bak && save renamed) > /dev/null
  run formats main~1 main
}
seen() { [[ $rc -eq 0 && "$(cat "$work/out")" == "rust/crates/dw-vault/src/file.rs type:Stored" ]]; }
shape $'enum Stored {\n    Paid {\n        at: u64,\n    },\n    last,\n}'
check "stored types: a variant after one with fields of its own" seen
shape $'#[serde(\n    rename_all = "last",\n    default\n)]\npub struct Stored {\n    a: u8,\n}'
check "stored types: an attribute over several lines" seen
shape $'pub(in crate::api) struct Stored(\n    u8,\n    last,\n);\nfn x() {}'
check "stored types: a tuple struct over several lines" seen
shape $'pub struct Stored<T> {\n    #[serde(rename = "{")]\n    a: T, // }\n    last: u8,\n}'
check "stored types: brackets in strings and comments do not end it" seen
shape $'pub struct Stored {\n    a: u8,\n}\n\nfn last() {}'
check "stored types: what follows it does not count" '[[ $rc -eq 0 && ! -s "$work/out" ]]'
lines() { # lines OLD NEW: those texts as the stored constant of two commits
  (cd "$base/repo" && printf '%s\n' 'struct Stored(u8);' "$1" > rust/crates/dw-vault/src/file.rs && save old && printf '%s\n' 'struct Stored(u8);' "$2" > rust/crates/dw-vault/src/file.rs && save new) > /dev/null
  run formats main~1 main
}
lines $'const FORMAT: &[u8] = &[\n    1,\n    2,\n];' $'const FORMAT: &[u8] = &[\n    1,\n    3,\n];'
check "stored constants: a value on a line of its own counts" '[[ $rc -eq 0 ]] && grep -qx "rust/crates/dw-vault/src/file.rs FORMAT" "$work/out"'
lines $'const FORMAT: &[u8] = &[1, 2];' $'pub(crate) const FORMAT: &[u8] = &[\n    1, // one\n    2,\n];'
check "stored constants: new line breaks and comments alone do not" '[[ $rc -eq 0 && ! -s "$work/out" ]]'
lines $'const FORMAT: &str = "\nCREATE a;\nCREATE b;\n";' $'const FORMAT: &str = "\nCREATE a;\nCREATE c;\n";'
check "stored constants: a semicolon in a text does not end one" '[[ $rc -eq 0 ]] && grep -qx "rust/crates/dw-vault/src/file.rs FORMAT" "$work/out"'
lines $'mod a {\n    const FORMAT: u8 = 1;\n}\nmod b {\n    const FORMAT: u8 = 1;\n}' $'mod a {\n    const FORMAT: u8 = 1;\n}\nmod b {\n    const FORMAT: u8 = 2;\n}'
check "stored constants: every one of that name in the file counts" '[[ $rc -eq 0 ]] && grep -qx "rust/crates/dw-vault/src/file.rs FORMAT" "$work/out"'
lines $'const FORMAT: &str = "a b";' $'const FORMAT: &str = "a  b";'
check "stored constants: blanks inside a text count" '[[ $rc -eq 0 ]] && grep -qx "rust/crates/dw-vault/src/file.rs FORMAT" "$work/out"'
lines $'const FORMAT: [u8;\n    2] = {\n    /* const FORMAT: u8 = 1; */\n    let a = 1;\n    [a, 2]\n};' $'const FORMAT: [u8; 2] = {\n    let a = 1;\n    [a, 3]\n};'
check "stored constants: neither a type, a comment nor a block ends one early" '[[ $rc -eq 0 ]] && grep -qx "rust/crates/dw-vault/src/file.rs FORMAT" "$work/out"'
lines $'const FORMAT: &[u8] = &[1];' $'const FORMAT: &[u8] = &[\n    1,'
check "stored constants: one that does not end is refused" 'refused "cannot read FORMAT in rust/crates/dw-vault/src/file.rs"'
shape $'pub struct Stored {\n    a: u8, // last'
check "stored types: one that does not end is refused" 'refused "cannot read Stored in rust/crates/dw-vault/src/file.rs"'
run phone_change
check "stored formats: a phone-only change does not count for a desktop release" '[[ $rc -eq 0 && ! -s "$work/out" ]]'
run phone_change --phones
check "stored formats: it does with --phones" '[[ "$(cat "$work/out")" == "rust/crates/dw-app/src/pin_unlock.rs SEAL_VERSION" ]]'

# GitHub calls a run queued while one of its jobs waits, also when others have run. With one job it has not started then.
for w in macos-qa linux-smoke; do
  jobs=$(awk '/^[a-z]/ {on = $1 == "jobs:"} on && /^  [A-Za-z_][A-Za-z0-9_-]*:/' "$root/.github/workflows/$w.yml")
  echo "$jobs" > "$work/out"
  check "$w.yml has one job, so a queued run of it has not started" '[[ $(wc -l < "$work/out") -eq 1 && -n "$jobs" ]] && ! grep -q "^    strategy:" "$root/.github/workflows/$w.yml"'
done

# --- nothing else makes a release Latest, and the list of stored formats is complete
others=$(cd "$root" && git grep -nE 'make_latest|gh release edit[^#]*--latest( |$)|--latest=true' -- .github ci scripts |
  grep -vE '^ci/release/(promote|promotion-test)\.sh:|^ci/release/fake-github\.py:|make_latest(=|: ")false' || true)
echo "$others" > "$work/out"
check "only promote.sh asks GitHub for Latest" '[[ -z "$others" ]]'
run "$root/ci/release/stored-formats.sh" check
check "stored-formats.txt names every version constant" '[[ $rc -eq 0 ]]'
exit "$fail"
