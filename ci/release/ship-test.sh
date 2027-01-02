#!/usr/bin/env bash
# ship.sh from a commit to a released version, against fake-github.py and a throwaway repository. No network. The runs it
# starts get their titles from the workflows' own `run-name`, so a title that ship.sh or the gate would not find fails here.
# The groups of cases run side by side, each in its own copy of the repository.
# shellcheck disable=SC2016,SC2034,SC2329 # check() takes expressions as strings
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)
base=$(mktemp -d)
trap 'rm -rf "$base"' EXIT
work=$base
fail=0
check() {
  if eval "$2"; then echo "ok   $1"; else
    echo "FAIL $1"
    sed 's/^/     | /' "$work/out" | tail -n 25
    fail=1
  fi
}
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null GIT_CONFIG_COUNT=0 DW_RETRY_SECONDS=0 DW_POLL_SECONDS=0 GH_TOKEN=x
export WORKFLOWS=$root/.github/workflows

# --- main: v1.0.0 is out, `new` is the commit to ship as v1.0.1
ssh-keygen -q -t ed25519 -N '' -f "$base/key"
git init -q --bare "$base/origin"
git init -q -b main "$base/repo"
cd "$base/repo"
git config user.name t
git config user.email t@example.invalid
git config gpg.format ssh
git config user.signingkey "$base/key"
git remote add origin "$base/origin"
mkdir -p ci docs/release rust/crates/dw-app .github/workflows
# This test's own release key, which signs SHA256SUMS as the signing run does.
mkdir -m 700 "$base/gnupg"
gpg --homedir "$base/gnupg" --batch --quiet --passphrase '' --quick-generate-key release@example.invalid ed25519 sign never 2> /dev/null
gpg --homedir "$base/gnupg" --batch --armor --export > docs/release/release-key.asc
echo "{\"pgp_fingerprint\": \"$(gpg --homedir "$base/gnupg" --batch --with-colons --list-keys 2> /dev/null | awk -F: '$1 == "fpr" {print $10; exit}')\"}" > docs/release/signing-identities.json
python3 -I "$root/ci/release/build-fixture.py" "$base/build" 1.0.1 1021 "$base/gnupg"
cp "$root/.github/workflows/release-publish-signed.yml" .github/workflows/
cp -R "$root/ci/release" "$root/ci/github" ci/
echo 'rust/crates/dw-app/format.rs FORMAT' > ci/release/stored-formats.txt
echo 'const FORMAT: u32 = 1;' > rust/crates/dw-app/format.rs
echo '{"version": "1.0.0"}' > rust/crates/dw-app/tauri.conf.json
echo 'run-name: Publish signed release' > .github/workflows/release-publish-signed.yml.new
mv .github/workflows/release-publish-signed.yml "$base/publish.yml" && mv .github/workflows/release-publish-signed.yml.new .github/workflows/release-publish-signed.yml
git add .github ci docs rust && git commit -q -m one && git tag v1.0.0
echo '{"version": "1.0.1"}' > rust/crates/dw-app/tauri.conf.json
echo 'What is new.' > docs/release/1.0.1-notes.md
git add docs rust && git commit -q -m "the older publishing workflow"
early=$(git rev-parse HEAD)
git rm -q docs/release/1.0.1-notes.md
mkdir -p docs/release
echo '{"version": "1.0.0"}' > rust/crates/dw-app/tauri.conf.json
cp "$base/publish.yml" .github/workflows/release-publish-signed.yml
git add .github rust && git commit -q -m "the pre-release route"
echo '{"version": "1.0.1"}' > rust/crates/dw-app/tauri.conf.json
git add rust && git commit -q -m "no notes"
bare=$(git rev-parse HEAD)
echo 'What is new.' > docs/release/1.0.1-notes.md
git add docs && git commit -q -m two
new=$(git rev-parse HEAD)
git push -q origin main v1.0.0
mkdir "$base/bin"
cp "$root/ci/release/fake-github.py" "$base/bin/gh"
if ! command -v sha256sum > /dev/null; then printf '#!/usr/bin/env bash\nexec shasum -a 256 "$@"\n' > "$base/bin/sha256sum"; chmod +x "$base/bin/sha256sum"; fi
export PATH="$base/bin:$PATH"

fresh() { # a GitHub where v1.0.0 is Latest and nothing of v1.0.1 exists
  export FAKE=$work/gh
  rm -rf "$FAKE" && mkdir -p "$FAKE"
  git push -q origin :refs/tags/v1.0.1 2> /dev/null || true
  git tag -d v1.0.1 > /dev/null 2>&1 || true
  jq -n --arg m "$(git rev-parse main)" --arg n "$new" '{next: 100, latest: 1, issues: {}, heads: {main: $m, "v1.0.1": $n}, signatures: {},
    runs: {"ci.yml": [], "nightly.yml": [], "release.yml": [], "release-sign-stable.yml": [], "release-publish-signed.yml": [], "macos-qa.yml": [], "rc-smoke.yml": [], "linux-smoke.yml": []},
    releases: [{id: 1, tag_name: "v1.0.0", draft: false, prerelease: false, body: "", assets: [{name: "stable-update.json"}, {name: "stable-update.json.asc"}], author: {login: "github-actions[bot]"}, published_at: "2026-01-01T00:00:00Z"}]}' > "$FAKE/state.json"
}
state() { jq -r "$1" "$FAKE/state.json"; }
set_state() { jq "$1" "$FAKE/state.json" > "$FAKE/s" && mv "$FAKE/s" "$FAKE/state.json"; }
ship() { rc=0; ci/release/ship.sh v1.0.1 --repo o/r "$@" > "$work/out" 2>&1 || rc=$?; }
says() { [[ $rc -eq $1 ]] && grep -qF -- "$2" "$work/out"; }
ended() { set_state "(.runs[\"$1\"] | last) |= (.status = \"completed\" | .conclusion = \"$2\")"; } # ended WORKFLOW CONCLUSION
tests() { # tests CONCLUSION [TITLE]: the unfinished runs of the three test workflows, whose title has TITLE, end so
  set_state "reduce (\"macos-qa.yml\", \"rc-smoke.yml\", \"linux-smoke.yml\") as \$w (.; .runs[\$w] |= map(if .status != \"completed\" and (.display_title | contains(\"${2:-}\")) then .status = \"completed\" | .conclusion = \"$1\" else . end))"
}
titles() { state ".runs[\"$1\"][] | .display_title"; }
build_sum() { sed "s/^[0-9a-f]*\(  .*setup\.exe\)\$/$(sha256sum < "$base/build/dist-windows/dashpay-desktop-1.0.1-windows-x64-setup.exe" | cut -d' ' -f1)\1/" "$base/build/release/SHA256SUMS" | LC_ALL=C sort -k2 | sha256sum | cut -d' ' -f1; }
released_sum() { sha256sum < "$base/build/release/SHA256SUMS" | cut -d' ' -f1; }
manifest_sum() { sha256sum < "$base/build/manifest" | cut -d' ' -f1; }
count() { state ".runs[\"$1\"] | length"; }
last() { state ".runs[\"$1\"] | last | $2"; }
latest() { gh api repos/o/r/releases/latest --jq .tag_name; }
build() { # the tag's push starts the build, which GitHub does and not ship.sh
  local a=$FAKE/artifacts/50 f
  mkdir -p "$a"
  cp -R "$base/build/unsigned" "$a/unsigned-signing-inputs-v1.0.1"
  cp -R "$base/build/macos" "$a/macos-signed-v1.0.1"
  for f in "$a"/*/*; do echo "$(sha256sum < "$f" | cut -d' ' -f1) release.yml refs/tags/v1.0.1 $new"; done > "$FAKE/attested-by"
  touch "$FAKE/attested"
  set_state ".runs[\"release.yml\"] += [{id: 50, event: \"push\", head_branch: \"v1.0.1\", head_sha: \"$new\", status: \"${1:-completed}\", conclusion: ${2:-\"success\"}, run_attempt: 1, created_at: \"2026-01-04T00:00:00Z\", display_title: \"x\"}]"
}
windows() { set_state ".signatures[\"v1.0.1\"] = {sha: \"$(printf 'c%.0s' $(seq 40))\", files: [\"v1.0.1/win/dashpay-desktop-1.0.1-windows-x64-setup.exe.pem\"]} | .signatures[\"$(printf 'c%.0s' $(seq 40))\"] = .signatures[\"v1.0.1\"]"; }
signed() { # the signing run succeeds and leaves its artifact
  ended release-sign-stable.yml success
  mkdir -p "$FAKE/artifacts/$(last release-sign-stable.yml .id)"
  cp -R "$base/build/signed" "$FAKE/artifacts/$(last release-sign-stable.yml .id)/stable-signed-v1.0.1"
}
published() { # what the publishing run leaves: the 12 files and the page
  local f id=900 list=
  ended release-publish-signed.yml success
  for f in "$base/build/release"/*; do
    cp "$f" "$FAKE/asset-$id"; list+="$id ${f##*/}"$'\n'; id=$((id + 1))
  done
  cp "$base/build/release/SHA256SUMS" "$FAKE/SHA256SUMS"
  cp "$base/build/manifest" "$FAKE/asset-990"; echo signature > "$FAKE/asset-991"; list+=$'990 stable-update.json\n991 stable-update.json.asc\n'
  for f in "$FAKE"/asset-*; do sha256sum < "$f" | cut -d' ' -f1; done >> "$FAKE/attested"
  echo "What is new." | python3 -I "$root/ci/release/release-page.py" under-test v1.0.1 > "$FAKE/page"
  while read -r id f; do [[ -z "$id" ]] || echo "$id $f sha256:$(sha256sum < "$FAKE/asset-$id" | cut -d' ' -f1)"; done <<< "$list" |
    jq -R 'select(. != "") | split(" ") | {id: (.[0] | tonumber), name: .[1], state: "uploaded", digest: .[2]}' | jq -s . > "$FAKE/assets"
  jq --slurpfile a "$FAKE/assets" --rawfile p "$FAKE/page" '.releases = [{id: 2, tag_name: "v1.0.1", draft: false, prerelease: true, immutable: true, body: $p, assets: $a[0], author: {login: "github-actions[bot]"}, published_at: (now | floor | todate)}] + .releases' \
    "$FAKE/state.json" > "$FAKE/s" && mv "$FAKE/s" "$FAKE/state.json"
}
to_built() { fresh; ship --commit "$new"; build; ended ci.yml success; ended nightly.yml success; } # CI is green, and the app tests have not started
to_windows() { to_built; ship; tests success; }
to_sign() { to_windows; windows; ship; }
to_published() { to_sign; signed; ship; published; } # the app tests ran after the build, and those of the signed files have started
# As a version whose app tests did not run after its build: they start on the published files, with those of the signed files.
to_apps() { to_published; set_state '.runs["macos-qa.yml"] = [] | .runs["rc-smoke.yml"] = [] | .runs["linux-smoke.yml"] = []'; ship; }
to_released() { to_apps; tests success; ship; }

# --- the way through
way() {
  fresh; ship
  check "no tag yet: asks for a commit" 'says 11 "name it: --commit"'
  ship --commit "$bare"
  check "a commit without release notes is refused before anything is tagged" 'says 1 "no docs/release/1.0.1-notes.md" && [[ -z "$(git ls-remote origin refs/tags/v1.0.1)" ]]'
  ship --commit "$(git rev-parse v1.0.0)"
  check "a commit from before the pre-release route is refused" 'says 1 "is from before the pre-release route"'
  ship --commit "$early"
  check "also with the right version and notes, and nothing is tagged" 'says 1 "is from before the pre-release route" && [[ -z "$(git ls-remote origin refs/tags/v1.0.1)" ]]'
  ship --commit "$(git rev-parse "$bare^")"
  check "a commit with another version is refused" 'says 1 "is not 1.0.1"'
  set_state '.issues["release-hold"] = [{number: 7}]'; ship --commit "$new"
  check "a hold stops it before the tag" 'says 1 "release-hold issues: 7" && [[ -z "$(git ls-remote origin refs/tags/v1.0.1)" ]]'
  fresh; ship --commit "$new"
  check "the commit is tagged with a signed tag, and CI and Nightly start on it" \
    'says 10 "waiting for" && [[ $(git ls-remote origin "refs/tags/v1.0.1^{}" | cut -f1) == "$new" ]] && git cat-file -p v1.0.1 | grep -q "SSH SIGNATURE" && [[ $(count ci.yml) == 1 && $(last nightly.yml .head_branch) == v1.0.1 ]]'
  ship
  check "called again, it starts nothing twice" 'says 10 "the build of v1.0.1 to start" && [[ $(count ci.yml) == 1 && $(count nightly.yml) == 1 ]]'
  check "no app test starts before the build is done" '[[ $(count macos-qa.yml) == 0 && $(count rc-smoke.yml) == 0 && $(count linux-smoke.yml) == 0 ]]'
  build; ship
  check "with the build done all three app tests start at once, for exactly its files, whatever else is missing" \
    '[[ "$(titles macos-qa.yml)" == "macOS app test of v1.0.1, build 50, files $(build_sum)" && "$(titles rc-smoke.yml)" == "Windows app test of v1.0.1, build 50, files $(build_sum)" && "$(titles linux-smoke.yml)" == "Linux app test of v1.0.1, build 50, files $(build_sum)" && $(last linux-smoke.yml .inputs.sha) == "$new" ]]'
  check "it stops for the Windows signature, with the command, and says what still runs" \
    'says 11 "ci/release/windows-signature.sh v1.0.1 --run-id 50 --repo o/r" && grep -q "Still open, and needed before v1.0.1 is Latest: the macOS app test of the build.*the Windows app.*the Linux app" "$work/out" && grep -q "waiting for ci.yml.*nightly.yml" "$work/out"'
  ship
  check "called again, it starts no app test twice" '[[ $(count macos-qa.yml) == 1 && $(count rc-smoke.yml) == 1 && $(count linux-smoke.yml) == 1 ]]'
  ended ci.yml success; tests success; windows; ship
  check "it signs nothing while Nightly runs" 'says 10 "nightly.yml" && [[ $(count release-sign-stable.yml) == 0 ]]'
  ended nightly.yml success; ship
  check "the signing run starts, for this commit, build and signature, and it stops for the approval" \
    'says 11 "needs the approval of the owner (PastaPastaPasta), for commit $new. Only the owner approves; no agent does" && [[ "$(last release-sign-stable.yml .display_title)" == "Sign v1.0.1 at $new for a pre-release, build 50, Windows signature $(printf "c%.0s" $(seq 40))" && $(last release-sign-stable.yml .inputs.route) == prerelease ]]'
  set_state '(.runs["release-sign-stable.yml"] | last).status = "waiting"'; ship
  check "while nobody has approved, it says so and starts nothing" 'says 11 "waits for the approval of the owner (PastaPastaPasta), for commit $new. Only the owner approves; no agent does" && [[ $(count release-sign-stable.yml) == 1 ]]'
  signed; ship; sign=$(last release-sign-stable.yml .id)
  check "then it publishes, from the tag, with that signing run" \
    'says 10 "waiting for the publication" && [[ $(last release-publish-signed.yml .head_branch) == v1.0.1 && $(last release-publish-signed.yml .inputs.sign_run_id) == $(last release-sign-stable.yml .id) ]]'
  check "and tests meanwhile what only the signed files can show, taken from that signing run" \
    '[[ "$(titles rc-smoke.yml | tail -n 1)" == "Windows start test of v1.0.1, SHA256SUMS $(released_sum)" && "$(titles macos-qa.yml | tail -n 1)" == "macOS update test before release from v1.0.0 to v1.0.1, update manifest $(manifest_sum)" && "$(titles linux-smoke.yml | tail -n 1)" == "Linux update test before release from v1.0.0 to v1.0.1, update manifest $(manifest_sum)" ]] &&
     [[ $(last rc-smoke.yml .inputs.signing) == "$sign" && $(last macos-qa.yml .inputs.signing) == "$sign" && $(last macos-qa.yml .inputs.sha) == $(git rev-parse v1.0.0) ]]'
  ship
  check "called again during the publication, it starts nothing twice" 'says 10 "waiting for the publication" && [[ $(count macos-qa.yml) == 2 && $(count rc-smoke.yml) == 2 && $(count linux-smoke.yml) == 2 && $(count release-publish-signed.yml) == 1 ]]'
  published; tests success "Windows start"; tests success "macOS update"; set_state '(.runs["linux-smoke.yml"] | last).status = "in_progress"'; ship
  check "published, no test runs a second time, and nothing is promoted while one runs" \
    'says 10 "the Linux update test before the release" && [[ $(count macos-qa.yml) == 2 && $(count rc-smoke.yml) == 2 && $(count linux-smoke.yml) == 2 && $(latest) == v1.0.0 ]]'
  tests success; ship
  check "with all of them green the version is Latest, and the update tests with the real feed start" \
    'says 10 "v1.0.1 is released" && [[ $(latest) == v1.0.1 && "$(last linux-smoke.yml .display_title)" == "Linux update test from v1.0.0 to v1.0.1" && "$(last macos-qa.yml .display_title)" == "macOS update test from v1.0.0 to v1.0.1" && $(last macos-qa.yml .inputs.sha) == $(git rev-parse v1.0.0) ]]'
  ended linux-smoke.yml success; ended macos-qa.yml success; ship
  check "and at the end it says that the version is out, and what is left to do by hand" 'says 0 "v1.0.1 is released, and v1.0.0 updates to it" && grep -q "To start by hand: the update test on Windows" "$work/out"'
  n=$(state '[.runs[] | length] | add'); ship
  check "called once more it changes nothing" '[[ $rc -eq 0 && $(state "[.runs[] | length] | add") -eq $n ]]'

}

# --- the app tests of a build, and what stops there
before_signing() {
  local n
  to_built; ship; tests success "macOS"; tests failure "Windows"; windows; ship
  check "a failed app test stops it before the signing, with everything else green" \
    'says 1 "the Windows app test of the build ended '"'failure'"'" && grep -q "this publishes nothing of v1.0.1" "$work/out" && ! grep -q "reject the signing run" "$work/out" && [[ $(count release-sign-stable.yml) == 0 ]]'
  ship --again windows
  check "--again windows runs only that one anew, on the build" 'says 11 "started the Windows app test of the build" && [[ $(count rc-smoke.yml) == 2 && $(count macos-qa.yml) == 1 && $(count linux-smoke.yml) == 1 && "$(last rc-smoke.yml .display_title)" == "Windows app test of v1.0.1, build 50, files $(build_sum)" ]]'
  to_built; windows; ship
  check "the signing run does not wait for the app tests, and those still open are named" \
    'says 11 "approval of the owner (PastaPastaPasta)" && grep -q "none of the app tests has failed. Still open, and needed before v1.0.1 is Latest: the macOS app test of the build; the Windows app test of the build; the Linux app test of the build; Call this again right before the signing is approved" "$work/out" && [[ $(count release-sign-stable.yml) == 1 ]]'
  set_state '(.runs["release-sign-stable.yml"] | last).status = "waiting" | (.runs["macos-qa.yml"] | last).status = "in_progress"'; tests success "Windows"; ship
  check "they are named again while the approval waits, without the green one" 'says 11 "waits for the approval" && grep -q "Still open.*: the macOS app test of the build: .*; the Linux app test of the build: " "$work/out" && ! grep -q "Windows app test" "$work/out"'
  tests failure "Linux"; ship; sign=$(last release-sign-stable.yml .id)
  check "one that fails while the approval waits stops it, and it says to reject the signing run" \
    'says 1 "the Linux app test of the build ended '"'failure'"'" && grep -q "reject the signing run, .*/runs/$sign" "$work/out" && ! grep -q "waits for the approval" "$work/out"'
  signed; ship
  check "approved all the same, nothing is published" 'says 1 "the Linux app test of the build ended" && ! grep -q "reject the signing run" "$work/out" && [[ $(count release-publish-signed.yml) == 0 ]]'
  ship --again linux
  check "tested anew, the pre-release is published while tests are open" 'says 10 "waiting for the publication" && grep -q "Still open.*the macOS app test.*the Linux app test" "$work/out" && [[ $(count release-publish-signed.yml) == 1 ]]'
  published; tests success "update test"; tests success "Windows start"; tests success "macOS"; ship
  check "but it is not Latest while one is open" 'says 10 "waiting for the Linux app test: " && [[ $(latest) == v1.0.0 ]]'
  tests failure "Linux app"; ship
  check "nor when that one fails" 'says 1 "the Linux app test ended" && [[ $(latest) == v1.0.0 ]]'
  to_built; windows; ship; signed; ship; tests failure "macOS app"; ended release-publish-signed.yml failure; ship
  check "a publication that stopped is not started again once an app test has failed" 'says 1 "the macOS app test of the build ended" && [[ $(count release-publish-signed.yml) == 1 ]]'
  to_built; tests_before=$(count macos-qa.yml); sed -i.bak d "$FAKE/attested-by"; ship
  check "a build whose files cannot be verified gets no test and no signature" 'says 1 "has no attestation from release.yml" && [[ $tests_before == 0 && $(count macos-qa.yml) == 0 && $(count release-sign-stable.yml) == 0 ]]'
  to_windows; windows; set_state '.runs["linux-smoke.yml"][0].display_title |= sub("build 50"; "build 49")'; ship
  check "the test of another build does not count" 'says 11 "started the Linux app test of the build" && [[ $(count linux-smoke.yml) == 2 ]]'
  to_windows; windows; set_state '.runs["linux-smoke.yml"][0].display_title |= sub("test of"; "test (some steps) of")'; ship
  check "nor does one of some steps" 'says 11 "started the Linux app test of the build" && [[ $(count linux-smoke.yml) == 2 ]]'
  to_windows; windows; set_state '.runs["linux-smoke.yml"][0].display_title |= ("x\n" + . + "\nx")'; ship
  check "nor one with that title on a line of its own" 'says 11 "started the Linux app test of the build" && [[ $(count linux-smoke.yml) == 2 ]]'
  to_windows; windows; set_state '.runs["linux-smoke.yml"][0].head_branch = "fix/x"'; ship
  check "nor one that ran on a branch" 'says 11 "started the Linux app test of the build" && [[ $(count linux-smoke.yml) == 2 ]]'
  to_windows; windows; set_state '.runs["linux-smoke.yml"] += [.runs["linux-smoke.yml"][0] | .id = 99 | .conclusion = "failure" | .created_at = "2026-01-06T00:00:00Z"]'; ship
  check "the newest one counts, when an older one was green" 'says 1 "the Linux app test of the build ended" && [[ $(count release-sign-stable.yml) == 0 ]]'
}

# --- the signed files, while they are published and after
while_publishing() {
  to_sign; ended release-sign-stable.yml success; ship
  check "when the signed files cannot be read, the publication goes on" 'says 10 "waiting for the publication" && grep -q "their tests start once they are published" "$work/out" && [[ $(count rc-smoke.yml) == 1 && $(count macos-qa.yml) == 1 ]]'
  to_sign; signed; FAIL_START=rc-smoke.yml ship
  check "when one of their tests cannot be started, the publication goes on too, and the others start" 'says 10 "waiting for the publication; the Windows start test to start; " && grep -q "cannot start the Windows start test; it is tried again once the version is published" "$work/out" && [[ $(count rc-smoke.yml) == 1 && $(count macos-qa.yml) == 2 && $(count release-publish-signed.yml) == 1 ]]'
  published; ship
  check "and that one starts then" 'says 10 "started the Windows start test" && [[ $(count rc-smoke.yml) == 2 && $(count macos-qa.yml) == 2 ]]'
  to_sign; ended release-sign-stable.yml success; ship; published; ship
  check "and their tests start on the published ones" 'says 10 "the Windows start test" && [[ "$(last rc-smoke.yml .display_title)" == "Windows start test of v1.0.1, SHA256SUMS $(released_sum)" && "$(last rc-smoke.yml .inputs.signing)" == null && $(count macos-qa.yml) == 2 && $(count linux-smoke.yml) == 2 ]]'
  to_published; tests failure "Windows start"; tests success; ship
  check "a signed installer that does not start keeps the version from Latest" 'says 1 "the Windows start test ended" && grep -q -- "--take-back v1.0.1" "$work/out" && [[ $(latest) == v1.0.0 ]]'
  ship --again windows
  check "--again windows then runs the whole app test on the published installer, which checks its signature too" 'says 10 "the Windows app test" && [[ $(count rc-smoke.yml) == 3 && "$(last rc-smoke.yml .display_title)" == "Windows app test of v1.0.1, SHA256SUMS $(released_sum)" ]]'
  tests success; ship
  check "and that one is enough" 'says 10 "v1.0.1 is released" && [[ $(latest) == v1.0.1 && $(count rc-smoke.yml) == 3 ]]'
  to_published; tests failure "macOS update"; tests success; ship
  check "an update that fails before the release keeps the version from Latest" 'says 1 "the macOS update test before the release ended" && [[ $(latest) == v1.0.0 ]]'
  ship --again update
  check "--again update runs only that one anew" 'says 10 "the macOS update test before the release" && [[ $(count macos-qa.yml) == 3 && $(count linux-smoke.yml) == 2 && "$(last macos-qa.yml .display_title)" == "macOS update test before release from v1.0.0 to v1.0.1, update manifest $(manifest_sum)" ]]'
  to_published; tests success; cp "$FAKE/asset-900" "$FAKE/keep"; set_state '.runs["linux-smoke.yml"][0].display_title |= sub("files [0-9a-f]{8}"; "files 00000000")'; ship
  check "a title with another checksum convinces this, but not the gate" 'says 1 "the promotion of v1.0.1 did not finish" && grep -q "Linux app test: no green run for these files" "$work/out" && [[ $(latest) == v1.0.0 ]]'
  ship --again linux; tests success; ship
  check "and the published files can be tested instead" 'says 10 "v1.0.1 is released" && [[ $(latest) == v1.0.1 ]]'
  to_sign; signed; set_state '.releases = []'; ship
  check "with no version out there is no update to test" 'says 10 "waiting for the publication" && [[ $(count macos-qa.yml) == 1 && $(count linux-smoke.yml) == 1 && $(count rc-smoke.yml) == 2 ]]'
  published; tests success; ship
  check "and a first version comes out without one" 'says 0 "No released version is older" && [[ $(latest) == v1.0.1 ]]'
}

# --- an update test that still waits for a machine at the promotion
not_started_macos() { not_started macos-qa macOS linux-smoke Linux; }
not_started_linux() { not_started linux-smoke Linux macos-qa macOS; }
not_started_rules() {
  to_published; tests success "Windows start"; ship
  check "with neither update test started it waits" 'says 10 "which have not started: the macOS update test before the release: " && [[ $(latest) == v1.0.0 && $(count macos-qa.yml) == 2 && $(count linux-smoke.yml) == 2 ]]'
  to_published; tests success "update test"; ship
  check "a Windows start test that has not started is waited for" 'says 10 "waiting for the Windows start test: " && ! grep -q "followed after the promotion" "$work/out" && [[ $(latest) == v1.0.0 ]]'
  # What the open test does while the gate runs: only the gate asks for attestations by then, before it lists the runs.
  mkdir "$work/tools"
  printf '%s\n' '#!/usr/bin/env bash' 'if [[ "$1" == attestation && -e "$FAKE/meanwhile" ]]; then bash "$FAKE/meanwhile"; rm "$FAKE/meanwhile"; fi' "exec '$base/bin/gh' \"\$@\"" > "$work/tools/gh"
  chmod +x "$work/tools/gh"
  meanwhile() { # meanwhile STATUS CONCLUSION [OPTION...]
    to_published; tests success "Windows start"; tests success "Linux update"
    printf '%s\n' "jq '(.runs[\"macos-qa.yml\"] | last) |= (.status = \"$1\" | .conclusion = $2)' '$FAKE/state.json' > '$FAKE/s' && mv '$FAKE/s' '$FAKE/state.json'" > "$FAKE/meanwhile"
    shift 2
    PATH="$work/tools:$PATH" ship "$@"
  }
  meanwhile in_progress null
  check "an open test that starts while the gate runs is no failure" 'says 10 "got its machine while the gate ran" && grep -q "newest: in_progress" "$work/out" && [[ $(latest) == v1.0.0 ]]'
  ship
  check "and is waited for" 'says 10 "waiting for the macOS update test before the release: " && [[ $(latest) == v1.0.0 ]]'
  meanwhile completed '"failure"' --again update
  check "one that fails while the gate runs is, and it is not started anew by an --again from before" 'says 1 "the promotion of v1.0.1 did not finish" && grep -q "the macOS update test before the release ended '"'failure'"'" "$work/out" && [[ $(latest) == v1.0.0 && $(count macos-qa.yml) == 2 ]]'
  to_published; tests success "Windows start"; tests success "Linux update"; set_state '.issues["release-hold"] = [{number: 7}]'; ship
  check "with one not started, another refusal of the gate is still one" 'says 1 "the promotion of v1.0.1 did not finish" && grep -q "release-hold issues: 7" "$work/out" && [[ $(latest) == v1.0.0 ]]'
  to_released; tests success; set_state '.runs["macos-qa.yml"] |= map(select(.display_title | contains("before release") | not))'; ship
  check "a released version without a test from before the release gets none" 'says 0 "v1.0.1 is released, and v1.0.0 updates to it" && [[ $(titles macos-qa.yml | grep -c "before release") == 0 ]]'
}
not_started() { # not_started WORKFLOW SYSTEM WORKFLOW SYSTEM: the test that waits, and the other one
  local wf=$1.yml name=$2 owf=$3.yml oname=$4
  to_published; tests success "Windows start"; tests success "$oname update"; ship
  check "with only the $name one not started the version is Latest, the page says so, and that test is still waited for" \
  'says 10 "v1.0.1 is released. Waiting for the $name update test before the release: " && grep -q "followed after the promotion: the $name update" "$work/out" && [[ $(latest) == v1.0.1 && $(count "$wf") == 3 ]] && state ".releases[0].body" | grep -q "^| $name update test from v1.0.0 | \*\*had not run yet\*\*"'
  tests success "test from"; ship
  check "with only that $name one open it still waits" 'says 10 "v1.0.1 is released. Waiting for the $name update test before the release: " && [[ $(count "$wf") == 3 ]]'
  cp "$FAKE/state.json" "$work/open"
  tests failure "$name update test before"; ship
  check "when the $name one fails then, it says how to take the version back, and does not do it" 'says 1 "the $name update test before the release ended '"'failure'"'" && grep -q -- "--take-back v1.0.1" "$work/out" && [[ $(latest) == v1.0.1 ]]'
  ship --again update
  check "--again update runs only the $name one anew" 'says 10 "started the $name update test before the release" && [[ $(count "$wf") == 4 && $(count "$owf") == 3 ]]'
  cp "$work/open" "$FAKE/state.json"; tests success; ship
  check "when the $name one passes, the version is done" 'says 0 "v1.0.1 is released, and v1.0.0 updates to it"'
  to_published; tests success "Windows start"; tests failure "$oname update"; ship
  check "with the $name one not started and the $oname one failed it stops" 'says 1 "the $oname update test before the release ended" && [[ $(latest) == v1.0.0 ]]'
  to_published; tests success "Windows start"; tests success "$oname update"; tests failure "$name update"; ship --again update; ship
  check "a failed $name one that was started anew is waited for" 'says 10 "waiting for the $name update test before the release: " && [[ $(latest) == v1.0.0 && $(count "$wf") == 3 ]]'
  to_published; tests success "Windows start"; tests success "$oname update"; set_state "(.runs[\"$wf\"] | last).run_attempt = 2"; ship
  check "so is a $name one that somebody re-runs" 'says 10 "waiting for the $name update test before the release: " && [[ $(latest) == v1.0.0 ]]'
}

# --- a version whose app tests did not run after its build
late() {
  to_apps
  check "all three app tests start on the published files" \
    'says 10 "waiting for" && [[ "$(titles macos-qa.yml | head -n 1)" == "macOS app test of v1.0.1, SHA256SUMS $(released_sum)" && "$(titles rc-smoke.yml)" == "Windows app test of v1.0.1, SHA256SUMS $(released_sum)" && "$(titles linux-smoke.yml | head -n 1)" == "Linux app test of v1.0.1, SHA256SUMS $(released_sum)" && $(latest) == v1.0.0 ]]'
  check "and the signed installer needs no start test of its own" '[[ $(count rc-smoke.yml) == 1 ]]'
  tests success macOS; tests success Windows; tests success "Linux update"; ship
  check "it promotes nothing while one of them runs" 'says 10 "the Linux app test" && [[ $(latest) == v1.0.0 ]]'
  tests success; ship
  check "with all green the version is Latest" 'says 10 "v1.0.1 is released" && [[ $(latest) == v1.0.1 ]]'
}

# --- the Azure path avoids the detached YubiKey signature ---
azure_way() {
  to_windows; windows; ship --azure
  check "--azure starts the signing run without a detached Windows signature" \
    'says 11 "approval of the owner (PastaPastaPasta)" && [[ $(last release-sign-stable.yml .inputs.windows_sig_ref) == "" ]] && [[ "$(last release-sign-stable.yml .display_title)" == *"Windows signature Azure Artifact Signing" ]]'
  signed; ship --azure
  check "a completed Azure signing run goes on to publication" \
    'says 10 "waiting for the publication" && [[ $(last release-publish-signed.yml .inputs.sign_run_id) == $(last release-sign-stable.yml .id) ]]'
  to_windows
  set_state '(.runs["ci.yml"] | last).status = "in_progress" | (.runs["ci.yml"] | last).conclusion = ""'
  cat > "$FAKE/meanwhile" <<'SH'
jq '(.runs["ci.yml"] | last).status = "completed" | (.runs["ci.yml"] | last).conclusion = "success"' "$FAKE/state.json" > "$FAKE/s" && mv "$FAKE/s" "$FAKE/state.json"
SH
  MEANWHILE_CALL=8 DW_POLL_SECONDS=0 ship --azure --wait
  check "--azure survives --wait's next call" \
    'says 11 "the approval of the owner (PastaPastaPasta)" && [[ $(last release-sign-stable.yml .inputs.windows_sig_ref) == "" ]]'
}

test_plan() {
  echo 'const FORMAT: u32 = 2;' > rust/crates/dw-app/format.rs
  git add rust && git commit -q -m "another stored format" && git push -q origin main
  new=$(git rev-parse HEAD)
  local url=https://github.com/o/r/pull/9#issuecomment-500
  to_built; ship
  check "with a changed stored format it says right after the build that the test plan can start, and what to write" \
    'says 11 "windows-signature.sh" && grep -q "needs its test plan .* and it can start now: since v1.0.0: rust/crates/dw-app/format.rs FORMAT" "$work/out" && grep -qxF "  Test plan passed: v1.0.0 to v1.0.1, build files $(build_sum)" "$work/out"'
  ship
  check "and again with the next call, from the title of the run" 'grep -qxF "  Test plan passed: v1.0.0 to v1.0.1, build files $(build_sum)" "$work/out"'
  ship --plan-result "$url"
  check "but not once there is a result" '! grep -q "Test plan passed" "$work/out"'
  to_published; tests success
  set_state ".people = {tester: \"write\"} | .texts[\"500\"] = {user: {login: \"tester\"}, body: \"Test plan passed: v1.0.0 to v1.0.1, build files $(build_sum)\"}"; ship --plan-result "$url"
  check "that line, written before the signing, is enough" 'says 10 "v1.0.1 is released" && [[ $(latest) == v1.0.1 ]]'
  to_apps; tests success; ship
  check "with a changed stored format it stops for the test plan, and says what to write" \
    'says 11 "v1.0.1 needs the result of its test plan" && grep -qF "Test plan passed: v1.0.0 to v1.0.1, SHA256SUMS $(sha256sum < "$FAKE/SHA256SUMS" | cut -d" " -f1)" "$work/out" && [[ $(latest) == v1.0.0 ]]'
  ship --wait
  check "so does --wait" 'says 11 "v1.0.1 needs the result of its test plan" && [[ $(latest) == v1.0.0 ]]'
  ship --plan-result "$url"
  check "a result that cannot be read is no result" 'says 11 "cannot read --plan-result" && [[ $(latest) == v1.0.0 ]]'
  set_state ".people = {tester: \"write\"} | .texts[\"500\"] = {user: {login: \"tester\"}, body: \"Test plan passed: v1.0.0 to v1.0.1, SHA256SUMS $(sha256sum < "$FAKE/SHA256SUMS" | cut -d' ' -f1)\"}"
  set_state '.issues["release-hold"] = [{number: 7}]'; ship --plan-result "$url"
  check "a hold is a hold, with a result too" 'says 1 "release-hold issues: 7" && [[ $(latest) == v1.0.0 ]]'
  set_state '.issues = {} | (.runs["linux-smoke.yml"] | last).status = "in_progress" | (.runs["linux-smoke.yml"] | last).conclusion = ""'
  mkdir "$work/tools" # between two calls of --wait, every run ends
  printf '%s\n' '#!/usr/bin/env bash' 'jq ".runs |= map_values(map(if .status == \"completed\" then . else .status = \"completed\" | .conclusion = \"success\" end))" "$FAKE/state.json" > "$FAKE/s" && mv "$FAKE/s" "$FAKE/state.json"' > "$work/tools/sleep"
  chmod +x "$work/tools/sleep"
  PATH="$work/tools:$PATH" ship --wait --plan-result "$url"
  check "--plan-result survives --wait's next call, and the version comes out" 'says 0 "v1.0.1 is released, and v1.0.0 updates to it" && [[ $(latest) == v1.0.1 ]]'
}

# --- what goes wrong
before_release() {
  fresh; ship --commit "$new"; build completed '"failure"'; ship
  check "a failed build is re-run once" 'says 10 "failed jobs run once more" && [[ $(last release.yml .run_attempt) == 2 ]]'
  ended release.yml failure; ship
  check "and a second failure is for a person" 'says 1 "the build failed twice"'
  # A Nightly that skips its suites, because an earlier one passed them, is green and counts for nothing itself.
  skipped='.runs["nightly.yml"] += [(.runs["nightly.yml"][0] | .id = 90 | .jobs = ["decide"] | .status = "completed" | .conclusion = "success" | .created_at = "2026-01-06T00:00:00Z")]'
  to_windows; set_state "$skipped"; ship
  check "a green Nightly that skipped its suites starts no new one when a full one passed" 'says 11 "windows-signature.sh" && [[ $(count nightly.yml) == 2 ]]'
  to_windows; ended nightly.yml failure; set_state "$skipped"; ship
  check "nor does it hide a full one that is red" 'says 1 "nightly.yml is red on v1.0.1"'
  to_windows; windows; ended ci.yml failure; ship
  check "a red CI stops it before signing" 'says 1 "ci.yml is red on v1.0.1" && [[ $(count release-sign-stable.yml) == 0 ]]'
  to_sign; ended release-sign-stable.yml failure; ship
  check "a rejected or failed signing run stops it" 'says 1 "--again sign" && [[ $(count release-sign-stable.yml) == 1 ]]'
  ship --again sign
  check "--again sign starts a new one" 'says 11 "approval" && [[ $(count release-sign-stable.yml) == 2 ]]'
  to_windows; windows; set_state '(.runs["release.yml"] | last).head_sha = "e"'; ship
  check "a build of the commit that the tag named before does not count" 'says 10 "the build of v1.0.1 to start" && [[ $(count release-sign-stable.yml) == 0 ]]'
  to_windows; windows; set_state '.signatures |= with_entries(select(.key == "v1.0.1"))'; ship
  check "a Windows signature whose files GitHub does not show yet is waited for" 'says 10 "does not show its files yet"'
  # Somebody pushes another Windows signature: the request that is there still counts.
  windows_again() { set_state '.signatures["v1.0.1"].sha = ("d" * 40) | .signatures["d" * 40] = .signatures["v1.0.1"]'; ship; }
  to_sign; ended release-sign-stable.yml failure; windows_again
  check "a rejection holds when another Windows signature is pushed" 'says 1 "--again sign" && grep -q "names another Windows signature" "$work/out" && [[ $(count release-sign-stable.yml) == 1 ]]'
  set_state '.issues["release-hold"] = [{number: 7}]'; ship --again sign
  check "with a hold open, nobody is asked to approve" 'says 1 "release-hold issues: 7" && [[ $(count release-sign-stable.yml) == 1 ]]'
  set_state '.issues["release-hold"] = []'; ship --again sign
  check "--again sign then uses the newest Windows signature" 'says 11 "approval" && [[ $(count release-sign-stable.yml) == 2 && $(last release-sign-stable.yml .inputs.windows_sig_ref) == "$(printf "d%.0s" $(seq 40))" ]] && ! grep -q "names another" "$work/out"'
  to_sign; set_state '(.runs["release-sign-stable.yml"] | last).status = "waiting" | (.runs["release.yml"] | last).id = 60'; cp -R "$FAKE/artifacts/50" "$FAKE/artifacts/60"; ship; tests success; ship
  check "a request for another build of the same commit is not brought up for approval" 'says 1 "is for another build than 60" && [[ $(count release-sign-stable.yml) == 1 ]]'
  to_sign; set_state '(.runs["release-sign-stable.yml"] | last).status = "waiting"'; windows_again
  check "nor does it put a second request beside one that waits" 'says 11 "waits for the approval of the owner (PastaPastaPasta)" && [[ $(count release-sign-stable.yml) == 1 ]]'
  ship --again sign
  check "not even with --again sign" 'says 11 "waits for the approval of the owner (PastaPastaPasta)" && [[ $(count release-sign-stable.yml) == 1 ]]'
  set_state '.issues["release-hold"] = [{number: 7}]'; ship
  check "and with a hold open, the one that waits is not brought up for approval" 'says 1 "release-hold issues: 7"'
  to_sign; signed; ship; ended release-publish-signed.yml failure; windows_again
  check "a signed version whose publication failed goes on, and is not signed again" \
    'says 10 "starts again where it stopped" && [[ $(count release-sign-stable.yml) == 1 && $(count release-publish-signed.yml) == 2 && $(last release-publish-signed.yml .inputs.sign_run_id) == $(last release-sign-stable.yml .id) ]]'
  to_sign; signed; ship; ended release-publish-signed.yml failure; ship
  check "a publication that stopped is started again" 'says 10 "starts again where it stopped" && [[ $(count release-publish-signed.yml) == 2 ]]'
  ended release-publish-signed.yml failure; ship; ended release-publish-signed.yml failure; ship
  check "but not for ever" 'says 1 "publishing failed 3 times" && [[ $(count release-publish-signed.yml) == 3 ]]'
}

after_publishing() {
  to_apps; tests failure Windows; tests success; ship
  check "a failed app test keeps the version from Latest and names both ways on" 'says 1 "--again windows" && grep -q -- "--take-back v1.0.1" "$work/out" && [[ $(latest) == v1.0.0 ]]'
  ship --again windows
  check "--again windows runs only that one anew" 'says 10 "the Windows app test" && [[ $(count rc-smoke.yml) == 2 && $(count macos-qa.yml) == 2 ]]'
  to_apps; tests success; set_state '.issues["release-hold"] = [{number: 7}]'; ship
  check "a hold opened during the tests keeps it from Latest" 'says 1 "the promotion of v1.0.1 did not finish" && grep -q "release-hold issues: 7" "$work/out" && [[ $(latest) == v1.0.0 ]]'
  # A version before it comes out right before the promotion's write, which is the first write here.
  to_apps; tests success
  git push -q -f origin v1.0.0:refs/tags/v0.9.5
  set_state '.releases += [.releases[] | select(.tag_name == "v1.0.0") | .id = 0 | .tag_name = "v0.9.5" | .body = "<!-- taken-back -->\nx\n<!-- /taken-back -->\n" | .prerelease = true] | .releases |= map(if .tag_name == "v1.0.0" then .prerelease = true | .body = "<!-- under-test -->\nx\n<!-- /under-test -->\n" else . end) | .latest = 0'
  echo "jq '.releases |= map(if .tag_name == \"v1.0.0\" then .prerelease = false | .body = \"\" else . end)' '$FAKE/state.json' > '$FAKE/s'; mv '$FAKE/s' '$FAKE/state.json'" > "$FAKE/meanwhile"
  MEANWHILE=1 ship
  check "a promotion that is undone is not taken for a release, and no update test starts" \
    'says 1 "the promotion of v1.0.1 did not finish" && grep -q "under test again; run this again" "$work/out" && [[ -e "$FAKE/meanwhile-done" && $(latest) == v1.0.0 && $(count linux-smoke.yml) == 2 ]]'
  ship
  check "and the next call promotes it" 'says 10 "v1.0.1 is released" && [[ $(latest) == v1.0.1 && $(count linux-smoke.yml) == 3 ]]'
}

others() {
  to_released; ended linux-smoke.yml failure; ended macos-qa.yml success; ship
  check "a failed update test says how to take the version back, and does not do it" 'says 1 "ci/release/promote.sh --take-back v1.0.1" && [[ $(latest) == v1.0.1 ]]'
  ship --again update
  check "--again update runs only the failed one anew" 'says 10 "v1.0.1 is released" && [[ $(count linux-smoke.yml) == 4 && $(count macos-qa.yml) == 3 ]]'
  to_released; ci/release/promote.sh --take-back v1.0.1 --reason "It loses the draft of a payment." --repo o/r > /dev/null 2>&1; ship
  check "a version that was taken back is not shipped again" 'says 1 "was taken back" && [[ $(latest) == v1.0.0 ]]'
  to_apps; set_state '.releases[0].prerelease = false | .latest = 2'; tests success; ship
  check "a version made Latest by hand is not taken for released" 'says 1 "it never passed its gate"'
  to_apps; FAIL_READ=releases/latest ship
  check "when GitHub does not answer it says so and does nothing" '[[ $rc -eq 1 ]] && grep -q "cannot read the Latest release" "$work/out"'
  to_windows; echo '# x' >> ci/release/gate-lib.sh; ship; git checkout -q ci/release
  check "an edited copy is refused" 'says 1 "differs from main"'
  to_windows; ship --wait
  check "--wait ends where a person is needed" 'says 11 "windows-signature.sh"'
}

# One bad answer before a good one changes nothing: gh prints the body of the error in front of it.
hiccup() { # hiccup PATH WORKFLOW WHAT CODE TEXT
  local n body
  n=$(count "$2")
  for body in none line; do
    rm -f "$FAKE/failed"; FAIL_BODY=$body FAIL_READ=$1 FAIL_TIMES=1 ship
    check "one bad answer about $3 (body: $body): the next one counts" 'says "'"$4"'" "'"$5"'" && [[ -s "$FAKE/failed" && $(count "'"$2"'") -eq '"$n"' ]]'
  done
}
one_bad_answer() {
  to_windows; hiccup release.yml/runs release.yml "the build" 11 "--run-id 50"
  to_sign; set_state '(.runs["release-sign-stable.yml"] | last).status = "waiting"'
  hiccup release-sign-stable.yml/runs release-sign-stable.yml "a signing run that waits for approval" 11 "waits for the approval"
  hiccup git/ref release-sign-stable.yml "the Windows signature" 11 "waits for the approval"
  hiccup git/trees release-sign-stable.yml "the Windows signature's files" 11 "waits for the approval"
  ended release-sign-stable.yml failure; hiccup release-sign-stable.yml/runs release-sign-stable.yml "a rejected signing run" 1 "--again sign"
  to_sign; signed; ship; hiccup release-publish-signed.yml/runs release-publish-signed.yml "the publication" 10 "waiting for the publication"
}

one_bad_answer_later() {
  to_apps; tests failure Windows; tests success; hiccup rc-smoke.yml/runs rc-smoke.yml "a red app test" 1 "--again windows"
  hiccup releases/tags rc-smoke.yml "the release" 1 "--again windows"
  to_released; ended linux-smoke.yml failure; ended macos-qa.yml success; hiccup linux-smoke.yml/runs linux-smoke.yml "a red update test" 1 "--take-back v1.0.1"
  hiccup o/r/releases linux-smoke.yml "the releases" 1 "--take-back v1.0.1"
}

no_answer() {
  # A list that cannot be read is not an empty one. It fails three times, so ship.sh gives up on it, and then works again.
  unread() { # unread PATH WORKFLOW WHAT
    local n
    n=$(count "$2"); rm -f "$FAKE/failed"; FAIL_READ=$1 FAIL_TIMES=3 ship
    check "no answer about $3: it stops, and starts and asks nothing" \
      'says 1 "GitHub does not answer" && [[ $(count "'"$2"'") -eq '"$n"' ]] && ! grep -qE "started|is missing|to start" "$work/out"'
  }
  to_windows; unread release.yml/runs release.yml "the build"
  windows; unread git/trees release-sign-stable.yml "the Windows signature"
  to_sign; set_state '(.runs["release-sign-stable.yml"] | last).status = "waiting"'; unread release-sign-stable.yml/runs release-sign-stable.yml "a signing run that waits for approval"
  ended release-sign-stable.yml failure; unread release-sign-stable.yml/runs release-sign-stable.yml "a rejected signing run"
  to_sign; signed; ship; unread release-publish-signed.yml/runs release-publish-signed.yml "the publication"
  to_apps; ended rc-smoke.yml failure; unread rc-smoke.yml/runs rc-smoke.yml "a red app test"
  to_released; ended linux-smoke.yml failure; unread linux-smoke.yml/runs linux-smoke.yml "a red update test"
}

somebody_else() {
  fresh; set_state ".runs[\"ci.yml\"] += [{id: 40, event: \"workflow_dispatch\", head_branch: \"fix/x\", head_sha: \"$new\", status: \"completed\", conclusion: \"success\", run_attempt: 1, created_at: \"2026-01-04T00:00:00Z\", display_title: \"x\", jobs: [\"Rust tests (Linux)\"]}]"; ship --commit "$new"
  check "a green CI run from a branch, without all of its jobs, does not count, and a full one is started" 'says 10 "started ci.yml on v1.0.1" && [[ $(count ci.yml) == 2 ]]'
  fresh; git tag -s -m x v1.0.1 "$early"; git push -q origin v1.0.1; set_state ".heads[\"v1.0.1\"] = \"$early\""; ship
  check "a tag from before the pre-release route goes the older way, and nothing is started for it" 'says 1 "ship it the older way" && [[ $(state "[.runs[] | length] | add") == 0 ]]'
  fresh; ship --commit "$new"; build completed '"cancelled"'; ship
  check "a build that somebody cancelled is not re-run" "says 1 \"the build ended 'cancelled'\" && [[ \$(last release.yml .run_attempt) == 1 ]]"
  to_sign; signed; ship; ended release-publish-signed.yml cancelled; ship
  check "nor is a cancelled publication" "says 1 \"the publication ended 'cancelled'\" && [[ \$(count release-publish-signed.yml) == 1 ]]"
  ship --again publish
  check "--again publish goes on with it" 'says 10 "waiting for the publication" && [[ $(count release-publish-signed.yml) == 2 ]]'
  to_sign; ended release-sign-stable.yml success
  gh workflow run release-publish-signed.yml --ref v1.0.1 -f tag=v1.0.1 -f release_run_id=50 -f sign_run_id="$(last release-sign-stable.yml .id)" -f dry_run=true; ended release-publish-signed.yml success; ship
  check "a dry run is not taken for the publication" 'says 10 "waiting for the publication" && [[ $(count release-publish-signed.yml) == 2 ]]'
  ended release-publish-signed.yml success; cp "$FAKE/state.json" "$FAKE/before-it"; published; mv "$FAKE/state.json" "$FAKE/after-it"; mv "$FAKE/before-it" "$FAKE/state.json"
  echo "mv '$FAKE/after-it' '$FAKE/state.json'" > "$FAKE/meanwhile"; MEANWHILE_CALL=4 ship
  check "a publication that ends while it looks is no error" 'says 10 "was published just now" && [[ -e "$FAKE/meanwhile-done" ]]'

  fresh; git tag -s -m x v1.0.1 "$new"; ship --commit "$new"
  check "stopped between tagging and pushing, it goes on" 'says 10 "waiting for" && [[ $(git ls-remote origin "refs/tags/v1.0.1^{}" | cut -f1) == "$new" ]]'
  fresh; git tag -s -m x v1.0.1 "$bare"; ship --commit "$new"
  check "but not with a tag of another commit" 'says 1 "never pushed, and it names $bare" && [[ -z "$(git ls-remote origin refs/tags/v1.0.1)" ]]'
  fresh; git remote set-url origin "$work/nowhere"; ship --commit "$new"; git remote set-url origin "$work/origin"
  check "a remote that does not answer is not one without the tag" '[[ $rc -ne 0 ]] && ! grep -q "does not exist yet" "$work/out"'

  to_released; ended macos-qa.yml success; set_state '.runs["linux-smoke.yml"] |= .[:-1]'
  gh workflow run linux-smoke.yml --ref main -f tag=v1.0.0 -f sha=x -f update_to=1.0.1 -f only=update-first-start; ended linux-smoke.yml success; ship
  check "a run of some steps is not taken for the update test" 'says 10 "started the Linux update test"'
  to_apps; set_state '.releases[0] |= (.prerelease = false | .body = "What is new.") | .latest = 2'; tests failure Windows; tests success; ship
  check "a version made Latest by hand, without its notice, is not released either" 'says 1 "--again windows"'
  to_released; set_state '.releases = [{id: 9, tag_name: "v1.1.0", draft: false, prerelease: false, body: "", assets: [], author: {login: "x"}}] + .releases | .latest = 9'; n=$(count linux-smoke.yml); ship
  check "with a newer version out, a released one needs nothing more" 'says 0 "v1.1.0 came after it" && [[ $(count linux-smoke.yml) -eq $n ]]'
  set_state '(.releases[] | select(.tag_name == "v1.0.1") | .body) = "<!-- under-test -->\nx\n<!-- /under-test -->\n"'; ship
  check "but not one that somebody made a full release by hand" 'says 1 "never passed its gate. Take it back"'
  to_released; ended linux-smoke.yml success; ended macos-qa.yml success; set_state '(.releases[] | select(.tag_name == "v1.0.1")).name = "DashPay Desktop 1.0.1 (taken back)"'; ship
  check "a version whose title says that it was taken back is not released, whatever its page says" 'says 1 "Take it back again now: ci/release/promote.sh --take-back v1.0.1"'
  git tag -f v0.9.0 v1.0.0 > /dev/null 2>&1; git push -q -f origin v0.9.0
  to_apps; tests success
  set_state '.releases |= map(if .tag_name == "v1.0.0" then ., (. + {id: 0, tag_name: "v0.9.0"}) | (if .tag_name == "v1.0.0" then .assets = [] else . end) else . end)'; ship; tests success; ship
  check "the update is tested from a version that has an update manifest" 'says 10 "no update test from v1.0.0" && [[ "$(last linux-smoke.yml .display_title)" == "Linux update test from v0.9.0 to v1.0.1" ]]'
  to_sign; set_state '.releases = [{id: 9, tag_name: "v1.1.0", draft: false, prerelease: false, body: "", assets: [], author: {login: "x"}}] + .releases | .latest = 9'; ship
  check "and one that is not out yet cannot be released any more" 'says 1 "cannot be released any more"'
}

two_at_once() {
  # A second person calls ship.sh right before each call of this one. What starts the signing is asked for once, unless both
  # start it in the same moment; then the output names both.
  to_windows; windows; cp -R "$FAKE" "$work/before"
  MEANWHILE_CALL=0 ship; calls=$(cat "$FAKE/calls"); once=0 twice=0
  for ((c = 1; c <= calls; c++)); do
    rm -rf "$FAKE" && cp -R "$work/before" "$FAKE"; rm -f "$FAKE/calls"
    printf '%s\n' "cd '$PWD'" "unset MEANWHILE_CALL; ci/release/ship.sh v1.0.1 --repo o/r > '$FAKE/other.log' 2>&1 || true" > "$FAKE/meanwhile"
    MEANWHILE_CALL=$c ship
    case "$rc $(count release-sign-stable.yml)" in
      "10 1" | "11 1") once=$((once + 1)) ;;
      "11 2") if grep -q "was started twice at the same time" "$work/out"; then twice=$((twice + 1)); fi ;;
      *) echo "call $c: $rc, $(count release-sign-stable.yml) runs" >> "$work/odd" ;;
    esac
  done
  { cat "$work/odd" 2> /dev/null || true; echo "once $once, twice $twice of $calls"; } > "$work/out"
  to_windows; windows; ship; gh workflow run release-sign-stable.yml --ref main -f tag=v1.0.1 -f tag_sha="$new" -f release_run_id=50 -f windows_sig_ref="$(printf 'c%.0s' $(seq 40))" -f route=prerelease
  ended release-sign-stable.yml success; ship; newer_one=$rc; cp "$work/out" "$work/newer"
  check "two at once: when the newer of two requests of one second is approved, it goes on with that one" \
    '[[ $newer_one -eq 10 ]] && grep -q "waiting for the publication" "$work/newer" && [[ $(last release-publish-signed.yml .inputs.sign_run_id) == $(last release-sign-stable.yml .id) ]]'
  check "two at once: the signing is requested once, but for the one moment in which both start it, and that is said" \
    '[[ ! -e "$work/odd" && $twice -eq 1 && $((once + twice)) -eq $calls ]]'
}

feed() {
  # ci/github/stable-feed.sh: may the app say that nothing is published?
  fresh; feed_says() { rc=0; ci/github/stable-feed.sh o/r > "$work/out" 2>&1 || rc=$?; }
  manifest() { jq -n --arg f "$1" --arg t "$2" '{released: $f, expires: $t}' > "$FAKE/asset-7"; set_state '.releases[0].assets = [{id: 7, name: "stable-update.json"}, {id: 8, name: "stable-update.json.asc"}]'; }
  manifest 2026-01-01T00:00:00Z 2999-01-01T00:00:00Z; feed_says
  check "feed: a valid manifest is an update to find" '[[ $rc -eq 0 && "$(cat "$work/out")" == usable ]]'
  manifest 2020-01-01T00:00:00Z 2021-01-01T00:00:00Z; feed_says
  check "feed: an expired one is none" '[[ $rc -eq 0 ]] && grep -q "^none: the update manifest of v1.0.0 is valid from" "$work/out"'
  set_state '.releases[0].assets = [{id: 7, name: "stable-update.json"}]'; feed_says
  check "feed: nor is one without its signature" '[[ $rc -eq 0 ]] && grep -q "^none: v1.0.0 has no signed update manifest" "$work/out"'
  set_state '.releases[0].prerelease = true'; feed_says
  check "feed: with nothing Latest there is none" '[[ $rc -eq 0 ]] && grep -q "^none: no release is Latest" "$work/out"'
  FAIL_READ=releases/latest feed_says
  check "feed: no answer from GitHub is no answer" '[[ $rc -ne 0 ]] && ! grep -q "^none" "$work/out"'
}

signature_step() {
  fresh
  # windows-signature.sh with every tool it calls replaced, the push too: what it asks for, and when. A signature here is valid
  # when its commit is in `valid`; whether a real one is, release-publish-test.sh tests.
  git tag -s -m x v1.0.1 "$new"; git push -q origin v1.0.1; git config gpg.ssh.allowedSignersFile "$work/signers"; echo "t@example.invalid $(cat "$base/key.pub")" > "$work/signers"
  signed_tag=$(git rev-parse refs/tags/v1.0.1)
  tool() { printf '#!/usr/bin/env bash\n%s\n' "$2" > "$1"; chmod +x "$1"; }
  export HERE=$work
  mkdir "$work/tools"; tool "$work/tools/brew" 'echo /x'; echo '{"windows_leaf_sha256": "sha256:0"}' > docs/release/signing-identities.json
  tool ci/release/fetch-unsigned.sh 'while (($#)); do case $1 in --unsigned-dir | --sigs-dir) mkdir -p "$2"; echo x > "$2/unsigned.SHA256SUMS" ;; esac; shift; done'
  tool ci/release/fetch-windows-signature.sh 'grep -qx "$4" "$HERE/valid"'
  tool ci/github/windows-verify-pinned.sh 'exit 0'
  tool ci/release/sign-windows.sh 'echo "$6" >> "$HERE/pins" # --sigs-dir'
  # The first `refused` pushes fail; with the file `arrives` they arrive all the same.
  tool ci/release/push-detached-sigs.sh 'n=$(($(cat "$HERE/pushes") + 1)); echo $n > "$HERE/pushes"
    new() { git commit-tree "$(git mktree < /dev/null)" -m "$n $RANDOM"; }
    if ((n <= $(cat "$HERE/refused"))); then [[ ! -e "$HERE/arrives" ]] || { c=$(new); git push -q -f origin "$c:refs/heads/detached-sigs/v1.0.1"; echo "$c" >> "$HERE/valid"; }; exit 1; fi
    c=$(new); git push -q -f origin "$c:refs/heads/detached-sigs/v1.0.1"; echo "$c" >> "$HERE/valid"; echo "$c"'
  signs() { rc=0; : > "$work/pins"; echo 0 > "$work/pushes"; PATH="$work/tools:$PATH" ci/release/windows-signature.sh v1.0.1 --run-id 50 --repo o/r "$@" > "$work/out" 2>&1 || rc=$?; }
  pins() { wc -l < "$work/pins" | tr -d ' '; }
  there() { git ls-remote origin refs/heads/detached-sigs/v1.0.1 | cut -f1; }
  : > "$work/valid"; echo 0 > "$work/refused"; signs
  check "windows-signature.sh signs, pushes and names the commit" '[[ $rc -eq 0 && $(pins) == 1 && "$(tail -n 1 "$work/out")" == "Windows signature: $(there)" && ! -e "$(cat "$work/pins")" ]]'
  mv "$work/signers" "$work/known"; : > "$work/signers"; signs
  check "a tag signed by a key that nobody knows is refused" '[[ $rc -eq 1 && $(pins) == 0 ]] && grep -q "neither this machine nor GitHub knows the key" "$work/out"'
  set_state '.verified = true'; signs
  check "one whose key only GitHub knows is not" '[[ $rc -eq 0 ]]'
  mv "$work/known" "$work/signers"; signs
  check "started again, it asks for no PIN and names the same commit" '[[ $rc -eq 0 && $(pins) == 0 && $(cat "$work/pushes") == 0 && "$(tail -n 1 "$work/out")" == "Windows signature: $(there)" ]]'
  mv "$work/origin" "$work/away"; signs; mv "$work/away" "$work/origin"
  check "a remote that does not answer is no signature that fails" '[[ $rc -ne 0 && $(pins) == 0 ]] && ! grep -q -- "--again" "$work/out"'
  git push -q -f origin "$(git commit-tree "$new^{tree}" -m beside):refs/tags/v1.0.1"; signs; git push -q -f origin "$signed_tag:refs/tags/v1.0.1"
  check "a tag of a commit beside main is not signed, whoever signed the tag" '[[ $rc -eq 1 && $(pins) == 0 ]] && grep -q "which is not on main" "$work/out"'
  : > "$work/valid"; signs
  check "a signature there that is not valid for this build is for a person" '[[ $rc -eq 1 && $(pins) == 0 ]] && grep -q "To sign anew: --again" "$work/out"'
  signs --again
  check "--again signs anew" '[[ $rc -eq 0 && $(pins) == 1 ]]'
  git push -q origin :refs/heads/detached-sigs/v1.0.1; echo 2 > "$work/refused"; signs
  check "a push that fails twice is tried again, with one PIN" '[[ $rc -eq 0 && $(pins) == 1 && $(cat "$work/pushes") == 3 ]]'
  git push -q origin :refs/heads/detached-sigs/v1.0.1; touch "$work/arrives"; signs; rm "$work/arrives"
  check "a push that arrived although it failed counts" '[[ $rc -eq 0 && $(cat "$work/pushes") == 1 && "$(tail -n 1 "$work/out")" == "Windows signature: $(there)" ]]'
  # The remote is away right after the signing and comes back.
  git push -q origin :refs/heads/detached-sigs/v1.0.1; echo 0 > "$work/refused"
  tool ci/release/sign-windows.sh 'echo "$6" >> "$HERE/pins"; mv "$HERE/origin" "$HERE/away"'
  cp ci/release/push-detached-sigs.sh "$work/push"; tool ci/release/push-detached-sigs.sh 'if [[ -e "$HERE/away" ]]; then mv "$HERE/away" "$HERE/origin"; exit 1; fi; exec bash "$HERE/push" "$@"'
  signs
  check "a remote that is away right after the signing costs no signature" '[[ $rc -eq 0 && $(pins) == 1 && "$(tail -n 1 "$work/out")" == "Windows signature: $(there)" ]]'
  cp "$work/push" ci/release/push-detached-sigs.sh; tool ci/release/sign-windows.sh 'echo "$6" >> "$HERE/pins"'
  git push -q origin :refs/heads/detached-sigs/v1.0.1; echo 3 > "$work/refused"; tool "$work/tools/sleep" '[[ $(cat "$HERE/pushes") != 3 ]] || { c=$(git commit-tree "$(git mktree < /dev/null)" -m late); git push -q origin "$c:refs/heads/detached-sigs/v1.0.1"; echo "$c" >> "$HERE/valid"; }'; signs; rm "$work/tools/sleep"
  check "the last push is looked for too" '[[ $rc -eq 0 && $(cat "$work/pushes") == 3 && "$(tail -n 1 "$work/out")" == "Windows signature: $(there)" ]]'
  git push -q origin :refs/heads/detached-sigs/v1.0.1; echo 9 > "$work/refused"; signs
  check "when no push works, the signature is kept, and it says how to push it" \
    '[[ $rc -eq 1 && $(pins) == 1 && -s "$(cat "$work/pins")/unsigned.SHA256SUMS" ]] && grep -qF -- "--sigs-dir '"'"'$(cat "$work/pins")'"'"'" "$work/out" && grep -q "Do not sign again" "$work/out"'
  rm -rf "$(dirname "$(cat "$work/pins")")"
}

group() { # group NAME
  work=$base/$1
  mkdir "$work" && cp -R "$base/repo" "$work/repo" && cp -R "$base/origin" "$work/origin"
  cd "$work/repo"
  git remote set-url origin "$work/origin"
  "$1"
  exit "$fail"
}
pids=()
groups=(way before_signing while_publishing not_started_macos not_started_linux not_started_rules late azure_way test_plan before_release after_publishing others one_bad_answer one_bad_answer_later no_answer somebody_else two_at_once feed signature_step)
((!$#)) || groups=("$@") # name one or more to run only those
for g in "${groups[@]}"; do
  (group "$g") > "$base/$g.out" 2>&1 &
  pids+=($!)
done
for p in "${pids[@]}"; do wait "$p" || fail=1; done
for g in "${groups[@]}"; do cat "$base/$g.out"; done
exit "$fail"
