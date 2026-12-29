#!/usr/bin/env bash
# Test of ci/github/release-publish.sh, release-decide.sh and release-version.sh against a stateful fake
# `gh` and a scratch git repository:
#   - what each trigger publishes, and that nothing but a push to main or a release tag, on a commit that
#     is on main, ever reaches a write (the publish script's own check and the decide job's);
#   - the `continuous` swap under faults: a write that fails once, an outage from some write on, and a
#     kill of the script just before or just after some write, at every write of a full update. The end state
#     after the run (or after the next run, for an outage or a kill) is one complete generation: every
#     canonical asset present, binaries matching the SHA256SUMS next to them, no .old/.new left.
#
#   ci/github/release-publish-test.sh
# shellcheck disable=SC2015,SC2016,SC2034,SC2329 # check() takes expressions as strings; helpers run inside eval
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$(mktemp -d)
# The suites that run side by side, each the leader of its own process group: stopping the group also stops what a suite
# started, such as the stand-in for github.com.
child_pids=()
cleanup() {
  local status=$? pid
  trap - EXIT INT TERM
  for pid in ${child_pids[@]+"${child_pids[@]}"}; do kill -TERM -- "-$pid" 2>/dev/null || true; done
  for pid in ${child_pids[@]+"${child_pids[@]}"}; do
    wait "$pid" 2>/dev/null || true
    kill -KILL -- "-$pid" 2>/dev/null || true
  done
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null PYTHONDONTWRITEBYTECODE=1
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t

# The history: c1 <- c2 (origin/main) <- newer (docs only) <- code; `side` branches off c1.
repo=$work/repo
git init -q "$repo"
cd "$repo"
git commit -q --allow-empty -m c1
c1=$(git rev-parse HEAD)
git commit -q --allow-empty -m c2
c2=$(git rev-parse HEAD)
git update-ref refs/remotes/origin/main "$c2"
git checkout -q -b side "$c1"
git commit -q --allow-empty -m side
side=$(git rev-parse HEAD)
git checkout -q -b newer "$c2"
mkdir docs && echo a > docs/a.md && git add docs && git commit -q -m docs
newer=$(git rev-parse HEAD)
mkdir rust && echo a > rust/x.rs && git add rust && git commit -q -m code
code=$(git rev-parse HEAD)
echo b > docs/b.md && git add docs && git commit -q -m docs2
docsafter=$(git rev-parse HEAD)
git mv rust/x.rs docs/x.rs && git commit -q -m move
moved=$(git rev-parse HEAD)

# A stateful fake gh. State in $FS: ids (id<TAB>name), data/<id>, ref (the continuous tag), mut (writes so far).
# Faults: FAKE_FAIL_AT=k with FAKE_FAIL_MODE once (only write k fails), outage (write k and every later one
# fails), lateerr (write k takes effect but reports an error), kill (the calling script is SIGKILLed instead
# of doing write k) or killafter (after doing it); FAKE_FAIL_MODE=multi with FAKE_FAIL_AT="k1 k2 ..." fails each.
# FAKE_FAIL_DELETE=<name>: the first delete of the asset with that name fails.
# FAKE_API_ERROR=releases|assets|ref makes that read fail with a 503. FAKE_NO_DIGEST=1 leaves the digest out.
bin=$work/bin
mkdir "$bin"
cat > "$bin/gh" <<'FAKE'
#!/usr/bin/env bash
echo "$*" >> "$LOG"
FS=$FAKE_FS
e503() { echo "gh: Service Unavailable (HTTP 503)" >&2; exit 1; }
n404() { echo "gh: Not Found (HTTP 404)" >&2; exit 1; }
KILLAFTER=; LATE=
mutate() { # count a write; maybe fail or kill
  local n
  n=$(( $(cat "$FS/mut" 2>/dev/null || echo 0) + 1 )); echo "$n" > "$FS/mut"
  [[ -n "${FAKE_FAIL_AT:-}" ]] || return 0
  case "${FAKE_FAIL_MODE:-once}" in
    once) [[ $n -ne $FAKE_FAIL_AT ]] || { echo "gh: boom (HTTP 500)" >&2; exit 1; } ;;
    multi) [[ " $FAKE_FAIL_AT " != *" $n "* ]] || { echo "gh: boom (HTTP 500)" >&2; exit 1; } ;;
    outage) [[ $n -lt $FAKE_FAIL_AT ]] || { echo "gh: boom (HTTP 500)" >&2; exit 1; } ;;
    lateerr) [[ $n -ne $FAKE_FAIL_AT ]] || LATE=1 ;;
    kill) [[ $n -ne $FAKE_FAIL_AT ]] || { kill -9 "$PPID"; exit 1; } ;;
    killafter) [[ $n -ne $FAKE_FAIL_AT ]] || KILLAFTER=1 ;;
  esac
}
finish() {
  [[ -z "$LATE" ]] || { echo "gh: Bad Gateway (HTTP 502)" >&2; exit 1; }
  [[ -z "$KILLAFTER" ]] || kill -9 "$PPID"
  exit 0
}
id_of() { awk -F'\t' -v n="$1" '$2==n{print $1; exit}' "$FS/ids"; }
add_asset() { # name, source file
  local id=$(( $(cat "$FS/next") )); echo $((id + 1)) > "$FS/next"
  printf '%s\t%s\n' "$id" "$1" >> "$FS/ids"; cp "$2" "$FS/data/$id"
}
case "$1 $2" in
  "release upload")
    [[ -z "${FAKE_UPLOAD_FAIL:-}" ]] || { echo "gh: upload failed (HTTP 500)" >&2; exit 1; }
    mutate
    f=$4; n=${f##*/}
    if [[ " $* " == *" --clobber "* && -n "$(id_of "$n")" ]]; then
      old=$(id_of "$n"); awk -F'\t' -v id="$old" '$1!=id' "$FS/ids" > "$FS/ids.t" && mv "$FS/ids.t" "$FS/ids"; rm -f "$FS/data/$old"
    fi
    [[ -z "$(id_of "$n")" ]] || { echo "gh: asset under the same name already exists (HTTP 422)" >&2; exit 1; }
    add_asset "$n" "$f"; finish ;;
  "release create") mutate; finish ;;
  "release edit")
    mutate
    prev=; for a in "$@"; do [[ $prev != --notes ]] || printf "%s" "$a" > "$FS/notes"; prev=$a; done
    finish ;;
  "api "*)
    args=("$@"); method=GET; name=; sha=; path=
    for ((i = 0; i < ${#args[@]}; i++)); do
      case "${args[i]}" in
        -X) method=${args[i+1]} ;;
        name=*) name=${args[i]#name=} ;;
        sha=*) sha=${args[i]#sha=} ;;
        repos/*) path=${args[i]#repos/*/*/} ;;
      esac
    done
    case "$method $path" in
      "GET releases")
        [[ "${FAKE_API_ERROR:-}" != releases ]] || e503
        for t in ${FAKE_RELEASES:-}; do printf '%s\t1\tfalse\t%s\n' "$t" "${FAKE_ASSET_COUNT:-8}"; done
        for t in ${FAKE_DRAFTS:-}; do printf '%s\t2\ttrue\t0\n' "$t"; done
        [[ -z "${FAKE_CONT_RELEASE:-}" ]] || printf 'continuous\t42\tfalse\t%s\n' "$(wc -l < "$FS/ids")"
        exit 0 ;;
      "GET git/ref/heads/update-feed")
        [[ -z "${FAKE_NO_FEED_BRANCH:-}" ]] || n404
        echo 1111111111111111111111111111111111111111; exit 0 ;;
      "GET contents/candidate/latest.json?ref=update-feed")
        [[ "${FAKE_API_ERROR:-}" != feed ]] || e503
        [[ -f "$FS/feed" ]] || n404
        printf '%s\t%s\n' "$(git hash-object "$FS/feed")" "$(base64 < "$FS/feed" | tr -d '\n')"; exit 0 ;;
      "PUT contents/candidate/latest.json")
        in=; for ((i = 0; i < ${#args[@]}; i++)); do [[ ${args[i]} != --input ]] || in=${args[i+1]}; done
        [[ "$(jq -r .branch "$in")" == update-feed ]] || { echo "gh: wrong branch (HTTP 422)" >&2; exit 1; }
        have=; [[ ! -f "$FS/feed" ]] || have=$(git hash-object "$FS/feed")
        [[ "$(jq -r '.sha // ""' "$in")" == "$have" && -z "${FAKE_FEED_RACE:-}" ]] || { echo "gh: does not match (HTTP 409)" >&2; exit 1; }
        mutate
        jq -r .content "$in" | base64 --decode > "$FS/feed"
        jq -r '"feed commit: " + .message' "$in" >> "$LOG"; finish ;;
      "GET releases/42") cat "$FS/notes" 2>/dev/null; exit 0 ;;
      "GET releases/1/assets")
        [[ "${FAKE_API_ERROR:-}" != assets ]] || e503
        # The candidate's own latest.json (asset 201, under FS/data), as the --jq select prints its id.
        if [[ -n "${FAKE_RC_PUBLISHED:-}" ]]; then echo 201; exit 0; fi
        if [[ -n "${FAKE_TAG_MANIFEST:-}" && -f "${FAKE_TAG_MANIFEST}" ]]; then
          python3 - "$FAKE_TAG_MANIFEST" "${FAKE_TAG_DIGEST_MISMATCH:-}" <<'PY'
import json, sys
m = json.loads(open(sys.argv[1]).read())
mismatch = sys.argv[2] == "1"
for idx, (name, digest) in enumerate(sorted(m["files"].items()), 101):
    if mismatch and idx == 101:
        digest = "0" * 64
    print(f"{idx}\t{name}\tsha256:{digest}")
PY
          for x in ${FAKE_TAG_EXTRA:-}; do printf '%s\t%s\tsha256:%064d\n' 9$RANDOM "$x" 0; done
        fi
        exit 0 ;;
      "GET releases/42/assets")
        [[ "${FAKE_API_ERROR:-}" != assets ]] || e503
        while IFS=$'\t' read -r id n; do
          d=; [[ -n "${FAKE_NO_DIGEST:-}" ]] || d=sha256:$(sha256sum < "$FS/data/$id" | cut -d' ' -f1)
          printf '%s\t%s\t%s\n' "$id" "$n" "$d"
        done < "$FS/ids"
        exit 0 ;;
      "GET releases/assets/"*) cat "$FS/data/${path#releases/assets/}"; exit 0 ;;
      "PATCH releases/assets/"*)
        mutate
        id=${path#releases/assets/}
        [[ -z "$(id_of "$name")" ]] || { echo "gh: name already exists (HTTP 422)" >&2; exit 1; }
        awk -F'\t' -v id="$id" -v n="$name" 'BEGIN{OFS="\t"} $1==id{$2=n} {print}' "$FS/ids" > "$FS/ids.t" && mv "$FS/ids.t" "$FS/ids"
        finish ;;
      "DELETE releases/assets/"*)
        id=${path#releases/assets/}
        if [[ -n "${FAKE_FAIL_DELETE:-}" && ! -e "$FS/delete-failed" && "$(awk -F'\t' -v id="$id" '$1==id{print $2}' "$FS/ids")" == "$FAKE_FAIL_DELETE" ]]; then
          touch "$FS/delete-failed"; echo "gh: boom (HTTP 500)" >&2; exit 1
        fi
        mutate
        awk -F'\t' -v id="$id" '$1!=id' "$FS/ids" > "$FS/ids.t" && mv "$FS/ids.t" "$FS/ids"; rm -f "$FS/data/$id"
        finish ;;
      "GET git/ref/tags/continuous")
        [[ "${FAKE_API_ERROR:-}" != ref ]] || e503
        [[ -f "$FS/ref" ]] || n404
        cat "$FS/ref"; exit 0 ;;
      "PATCH git/refs/tags/continuous"|"POST git/refs") mutate; echo "$sha" > "$FS/ref"; finish ;;
    esac ;;
esac
exit 0
FAKE
chmod +x "$bin/gh"
if ! command -v sha256sum >/dev/null 2>&1; then
  printf '#!/usr/bin/env bash\nexec shasum -a 256 "$@"\n' > "$bin/sha256sum"
  chmod +x "$bin/sha256sum"
fi
FS=$work/fs
export PATH="$bin:$PATH" LOG=$work/log FAKE_FS=$FS

dist=$work/dist
mkdir -p "$dist"
ver=0.1.0-dev.7.g${c2:0:7}
for s in macos-universal.dmg windows-x64-setup.exe linux-x86_64.AppImage linux-amd64.deb linux-x86_64.flatpak sbom-rust.cdx.json sbom-npm.cdx.json; do echo "$s" > "$dist/dashpay-desktop-$ver-$s"; done
(cd "$dist" && sha256sum dashpay-desktop-* > SHA256SUMS)
export DIST=$dist OUT=$work/publish GITHUB_REPOSITORY=o/r GITHUB_RUN_NUMBER=7 GITHUB_RUN_ID=99 GITHUB_SERVER_URL=https://github.com GH_TOKEN=x
CN=(dashpay-desktop-continuous-macos-universal.dmg dashpay-desktop-continuous-windows-x64-setup.exe dashpay-desktop-continuous-linux-x86_64.AppImage dashpay-desktop-continuous-linux-amd64.deb
  dashpay-desktop-continuous-linux-x86_64.flatpak dashpay-desktop-continuous-sbom-npm.cdx.json dashpay-desktop-continuous-sbom-rust.cdx.json SHA256SUMS)

fail=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fail=1; fi; }
# run <event> <ref> <sha> <version>: prepare then publish; sets $status and $LOG
run() {
  local event=$1 ref=$2 sha=$3
  export VERSION=$4 GITHUB_EVENT_NAME=$event GITHUB_REF=$ref GITHUB_SHA=$sha
  : > "$LOG"
  status=0
  "${publish_sh:-$here/release-publish.sh}" prepare > "$work/prep.out" 2>&1 || status=$?
  [[ $status -ne 0 ]] || publish_only
}
publish_only() { # a wrapper shell takes the "Killed" notice of a SIGKILLed script
  status=0; bash -c '"$@"; exit $?' _ "${publish_sh:-$here/release-publish.sh}" publish > "$work/pub.out" 2>&1 || status=$?
}
refused() { check "$1" '[[ $status -ne 0 && ! -s "$LOG" ]]'; }
log_has() { grep -qF -- "$1" "$LOG"; }
line_of() { grep -nF -- "$1" "$LOG" | head -1 | cut -d: -f1; }
writes() { cat "$FS/mut" 2>/dev/null || echo 0; }

# The release's assets: the old generation holds "old:<name>" binaries and the SHA256SUMS that matches.
fs_reset() { rm -rf "$FS"; mkdir -p "$FS/data"; echo 100 > "$FS/next"; : > "$FS/ids"; echo 0 > "$FS/mut"; }
seed_old() {
  fs_reset
  local n t=$work/seed
  rm -rf "$t"; mkdir -p "$t"
  local names=("${CN[@]}")
  [[ -z "${SEED_NO_SBOM:-}" ]] || names=("${CN[@]/*sbom*/}") # a generation from before the SBOMs
  for n in "${names[@]}"; do [[ -z $n || $n == SHA256SUMS ]] || echo "old:$n" > "$t/$n"; done
  (cd "$t" && sha256sum dashpay-desktop-continuous-* > SHA256SUMS)
  for n in "${names[@]}"; do [[ -n $n ]] || continue; FS=$FS bash -c 'id=$(( $(cat "$FS/next") )); echo $((id+1)) > "$FS/next"; printf "%s\t%s\n" "$id" "$2" >> "$FS/ids"; cp "$1" "$FS/data/$id"' _ "$t/$n" "$n"; done
  echo "$c1" > "$FS/ref"; printf old-notes > "$FS/notes"
  export FAKE_CONT_RELEASE=1
}
body() { local id; id=$(awk -F'\t' -v n="$1" '$2==n{print $1; exit}' "$FS/ids"); [[ -z "$id" ]] || cat "$FS/data/$id"; }
leftovers() { awk -F'\t' '$2 ~ /\.(old|new)$/ || $2 == "txn.json"' "$FS/ids" | wc -l; }
# which generation the tag and the notes describe: old | new (the notes name the commit)
meta_gen() { if grep -q "commit $c2" "$FS/notes"; then echo new; else echo old; fi; }
# the tag and notes of generation $1 (old: tag c1, old notes; new: tag c2, new notes)
meta_ok() { [[ "$(meta_gen)" == "$1" && "$(cat "$FS/ref")" == "$([[ $1 == new ]] && echo "$c2" || echo "$c1")" ]]; }
# old | new | missing:<name> | mixed | badsums
# GEN_OLD_NO_SBOM=1: the old generation is from before the SBOMs, so a missing SBOM counts as old.
# GEN_NO_FLATPAK=1: leave the Flatpak out (a generation without one; gen_fp below).
gen_of() {
  local n g="" one want have
  [[ -n "$(body SHA256SUMS)" ]] || { echo "missing:SHA256SUMS"; return; }
  for n in "${CN[@]}"; do
    [[ $n == SHA256SUMS ]] && continue
    [[ -z "${GEN_NO_FLATPAK:-}" || $n != *.flatpak ]] || continue
    if [[ -z "$(body "$n")" ]]; then
      [[ -n "${GEN_OLD_NO_SBOM:-}" && $n == *sbom* ]] || { echo "missing:$n"; return; }
      one=old
    else
      case "$(body "$n")" in old:*) one=old ;; *) one=new ;; esac
      want=$(body SHA256SUMS | awk -v n="$n" '$2==n{print $1}')
      have=$(body "$n" | sha256sum | cut -d' ' -f1)
      [[ "$want" == "$have" ]] || { echo badsums; return; }
    fi
    [[ -z "$g" || "$g" == "$one" ]] || { echo mixed; return; }
    g=$one
  done
  echo "$g"
}

# --- refusals: no write, no gh call at all
fs_reset
run push refs/heads/dw/rel-release "$c2" "$ver";             refused "push to a feature branch publishes nothing"
run pull_request refs/pull/5/merge "$c2" "$ver";             refused "a pull request publishes nothing"
run workflow_dispatch refs/heads/main "$c2" "$ver";          refused "workflow_dispatch on main publishes nothing"
run workflow_dispatch refs/heads/dw/x "$c2" "$ver";          refused "workflow_dispatch on a branch publishes nothing"
run push refs/tags/v0.0.0-rel8 "$c2" 0.0.0-rel8;             refused "a dry-run tag publishes nothing"
check "a dry-run tag is skipped (exit 3), not failed" '[[ $status -eq 3 ]]'
run push refs/tags/v0.1.0-dev.3+abc "$c2" 0.1.0-dev.3+abc;   refused "a dev tag does not trigger a publish"
check "a dev tag is skipped (exit 3)" '[[ $status -eq 3 ]]'
run push refs/tags/v0.1.0 "$side" 0.1.0;                     refused "a release tag on a commit outside main publishes nothing"
run push refs/heads/main "$side" "0.1.0-dev.7.g${side:0:7}"; refused "main pointing outside origin/main publishes nothing"

# --- push to main, first publish (no continuous release, no tag)
fs_reset; unset FAKE_CONT_RELEASE
run push refs/heads/main "$c2" "$ver"
check "main: succeeds" '[[ $status -eq 0 ]]'
check "main: attest dir holds 5 bundles, 2 SBOMs, SHA256SUMS, 7 continuous files, SHA256SUMS.continuous" '[[ $(ls "$OUT/attest" | wc -l) -eq 16 ]]'
check "main: continuous SHA256SUMS lists stable names only" '[[ $(grep -c "dashpay-desktop-continuous-" "$OUT/continuous/SHA256SUMS") -eq 7 && $(wc -l < "$OUT/continuous/SHA256SUMS") -eq 7 ]]'
tag="v0.1.0-dev.7+${c2:0:7}"
check "main: immutable prerelease $tag, at the commit, a prerelease, not latest" \
  'log_has "release create $tag " && log_has "--target $c2" && log_has "--prerelease" && log_has "--latest=false"'
check "main: no draft, no delete" '! log_has "--draft" && ! log_has "DELETE"'
check "main: creates continuous" 'log_has "release create continuous "'

# --- push of a release tag: a version is a full release, a release candidate a prerelease
tag_bundles() { # the seven files under version $1, alone in their own dist
  rm -rf "$work/tagdist"; mkdir -p "$work/tagdist"
  for f in "$dist"/dashpay-desktop-"$ver"-*; do cp "$f" "$work/tagdist/$(basename "${f/$ver/$1}")"; done
  (cd "$work/tagdist" && sha256sum dashpay-desktop-* > SHA256SUMS); }
tag_bundles 0.1.0; fs_reset
DIST=$work/tagdist DW_ALLOW_UNSIGNED_STABLE=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
check "tag v0.1.0 (DW_ALLOW_UNSIGNED_STABLE=1, no app archive): full release, not prerelease, --latest=false so it never displaces a signed stable update manifest" \
  '[[ $status -eq 0 ]] && log_has "release create v0.1.0 " && ! log_has "--prerelease" && log_has "--latest=false"'
fs_reset
DIST=$work/tagdist DW_ALLOW_UNSIGNED_STABLE=1 DW_UPDATER_REQUIRED=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "DW_UPDATER_REQUIRED=1 refuses unsigned stable override without the update files"
tag_bundles 0.1.0-rc.1; fs_reset
DIST=$work/tagdist run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "tag v0.1.0-rc.1: a prerelease, not Latest" \
  '[[ $status -eq 0 ]] && log_has "release create v0.1.0-rc.1 " && log_has "--prerelease" && log_has "--latest=false"'
# r4687084410: publish must refuse staged $OUT/attest prepared for a different tag/version
tag_bundles 0.1.0-rc.2; fs_reset
DIST=$work/tagdist VERSION=0.1.0-rc.2 GITHUB_EVENT_NAME=push GITHUB_REF=refs/tags/v0.1.0-rc.2 GITHUB_SHA=$c2 publish_only
check "release-publish refuses staged attest dir prepared for a different tag (v0.1.0-rc.1 vs v0.1.0-rc.2)" \
  '[[ $status -ne 0 && $(writes) -eq 0 ]] && grep -q "prepared for a different" "$work/pub.out"'

# --- push to main again: the per-run release exists, continuous exists at the older commit
seed_old
FAKE_RELEASES="$tag" run push refs/heads/main "$c2" "$ver"
check "main rerun: succeeds" '[[ $status -eq 0 ]]'
check "main rerun: the immutable release is not created again" '! log_has "release create"'
check "main rerun: assets uploaded as .new, then renamed" 'log_has "release upload continuous" && log_has "name=dashpay-desktop-continuous-macos-universal.dmg.old" && log_has "name=dashpay-desktop-continuous-macos-universal.dmg" '
check "main rerun: SHA256SUMS is swapped last" '[[ $(line_of "name=SHA256SUMS.old") -gt $(line_of "name=dashpay-desktop-continuous-linux-amd64.deb.old") ]]'
check "main rerun: the tag moves after the assets, the .old copies go after the tag" \
  '[[ $(line_of "git/refs/tags/continuous") -gt $(line_of "name=SHA256SUMS.old") && $(line_of "DELETE") -gt $(line_of "git/refs/tags/continuous") ]] && log_has "-f sha=$c2"'
check "main rerun: ends as the complete new generation, nothing left over" '[[ $(gen_of) == new && $(leftovers) -eq 0 && $(cat "$FS/ref") == "$c2" ]]'
SEED_NO_SBOM=1 seed_old
FAKE_RELEASES="$tag" run push refs/heads/main "$c2" "$ver"
check "main after a generation without SBOMs: adds them, ends as the complete new generation" \
  '[[ $status -eq 0 && $(gen_of) == new && $(leftovers) -eq 0 && -n "$(body dashpay-desktop-continuous-sbom-rust.cdx.json)" ]]'
# a failed or cancelled update of that generation rolls back to it, without the SBOMs it never had
if [[ "${DW_TEST_FAST:-}" != 1 ]]; then
SEED_NO_SBOM=1 seed_old
FAKE_RELEASES="$tag" publish_only
total_nosbom=$(writes)
bad=0
for mode in once lateerr; do
  for ((k = 1; k <= total_nosbom; k++)); do
    SEED_NO_SBOM=1 seed_old
    FAKE_RELEASES="$tag" FAKE_FAIL_AT=$k FAKE_FAIL_MODE=$mode publish_only
    g=$(GEN_OLD_NO_SBOM=1 gen_of)
    if [[ $status -eq 0 ]]; then [[ $g == new ]] && meta_ok new || { echo "  no-sbom $mode@$k: exit 0 but $g"; bad=1; }
    else [[ $g == old && $(leftovers) -eq 0 ]] && meta_ok old || { echo "  no-sbom $mode@$k: exit $status, state $g, leftovers $(leftovers)"; bad=1; }; fi
  done
done
check "faults (once, lateerr) at each of the $total_nosbom writes of the first update with SBOMs end in one complete generation" '[[ $bad -eq 0 ]]'

# --- an older run finishing after a newer one must not move continuous back
seed_old; echo "$code" > "$FS/ref"
FAKE_RELEASES="" run push refs/heads/main "$c2" "$ver"
check "older run: succeeds, creates its own release, leaves continuous alone" \
  '[[ $status -eq 0 ]] && log_has "release create $tag " && ! log_has "release upload" && [[ $(gen_of) == old ]]'

# --- fault matrix over every write of a full update
seed_old
FAKE_RELEASES="$tag" run push refs/heads/main "$c2" "$ver"
total=$(writes)
check "a full update is $total writes" '[[ $total -ge 20 ]]'
for mode in once lateerr outage kill killafter; do
  bad=0
  for ((k = 1; k <= total; k++)); do
    seed_old
    export FAKE_RELEASES="$tag" FAKE_FAIL_AT=$k FAKE_FAIL_MODE=$mode
    publish_only; s1=$status
    unset FAKE_FAIL_AT FAKE_FAIL_MODE
    g1=$(gen_of); l1=$(leftovers)
    if [[ $mode == once || $mode == lateerr ]]; then
      # the run itself leaves one whole generation with its tag and notes: the new one, or the old one restored
      if [[ $s1 -eq 0 ]]; then [[ $g1 == new ]] && meta_ok new || { echo "  $mode@$k: exit 0 but $g1, tag $(cat "$FS/ref")"; bad=1; }
      else [[ $g1 == old && $l1 -eq 0 ]] && meta_ok old || { echo "  $mode@$k: exit $s1, state $g1, leftovers $l1, tag $(cat "$FS/ref"), notes $(meta_gen)"; bad=1; }; fi
    else
      # an outage or a kill may leave a gap; the next run repairs it.
      # First the next run's recovery on its own (its upload fails, so nothing of the new generation survives
      # it): whatever it keeps must be one whole generation, never a mix or a SHA256SUMS that disagrees, and
      # the tag and notes must describe that generation.
      FAKE_UPLOAD_FAIL=1 publish_only
      g2=$(gen_of)
      [[ $status -ne 0 && ( $g2 == old || $g2 == new ) && $(leftovers) -eq 0 ]] && meta_ok "$g2" ||
        { echo "  $mode@$k: recovery alone: exit $status, state $g2, leftovers $(leftovers), tag $(cat "$FS/ref"), notes $(meta_gen)"; bad=1; }
      publish_only
      [[ $status -eq 0 && $(gen_of) == new && $(leftovers) -eq 0 ]] && meta_ok new ||
        { echo "  $mode@$k: next run exit $status, state $(gen_of), leftovers $(leftovers)"; bad=1; }
    fi
  done
  check "faults ($mode) at each of the $total writes end in one complete generation, tag and notes matching" '[[ $bad -eq 0 ]]'
done
# an OLDER run after an interrupted update of the newer commit still repairs it (then leaves continuous alone)
bad=0
for ((k = 1; k <= total; k++)); do
  seed_old; echo "$c2" > "$FS/ref"
  FAKE_RELEASES="$tag" FAKE_FAIL_AT=$k FAKE_FAIL_MODE=killafter publish_only
  GITHUB_SHA=$c1 publish_only
  g=$(gen_of)
  [[ $status -eq 0 && ( $g == old || $g == new ) && $(leftovers) -eq 0 && "$(cat "$FS/ref")" == "$c2" && "$(meta_gen)" == "$g" ]] ||
    { echo "  older run after killafter@$k: exit $status, state $g, leftovers $(leftovers), tag $(cat "$FS/ref"), notes $(meta_gen)"; bad=1; }
done
check "an older run repairs an interrupted update of the newer commit (killafter at each write)" '[[ $bad -eq 0 ]]'
export GITHUB_SHA=$c2
unset FAKE_RELEASES
fi
# recovery without the API's digests: hashes the downloaded bodies
seed_old
FAKE_RELEASES="$tag" FAKE_FAIL_AT=12 FAKE_FAIL_MODE=kill publish_only
FAKE_RELEASES="$tag" FAKE_NO_DIGEST=1 publish_only
check "recovery without digests: complete new generation" '[[ $status -eq 0 && $(gen_of) == new && $(leftovers) -eq 0 ]]'
# an outage during the promotions fails the run and leaves one whole generation after the rollback attempt
seed_old
FAKE_RELEASES="$tag" FAKE_FAIL_AT=10 FAKE_FAIL_MODE=outage publish_only
check "outage mid-promotion leaves a failure exit" '[[ $status -ne 0 ]]'

# --- a failing read is not "absent": no write happens
for what in releases assets ref; do
  seed_old
  FAKE_RELEASES="" FAKE_API_ERROR=$what publish_only
  check "a fresh run (no immutable release yet): a failing $what read stops it before any write" '[[ $status -ne 0 && $(writes) -eq 0 ]]'
  seed_old
  FAKE_RELEASES="$tag" FAKE_API_ERROR=$what publish_only
  check "a rerun: a failing $what read stops it before any write" '[[ $status -ne 0 && $(writes) -eq 0 ]]'
done
seed_old
FAKE_RELEASES="$tag" FAKE_DRAFTS="" FAKE_ASSET_COUNT=3 publish_only
check "release exists with 3 of 8 assets: fails, writes nothing" '[[ $status -ne 0 && $(writes) -eq 0 ]]'
seed_old
FAKE_RELEASES="" FAKE_DRAFTS="$tag" publish_only
check "a draft with the tag: fails, writes nothing" '[[ $status -ne 0 && $(writes) -eq 0 ]]'
# leftovers + a failing asset listing: still nothing written
seed_old; echo x > "$work/x"; FS=$FS bash -c 'echo 200 > "$FS/next"; printf "200\tdashpay-desktop-continuous-linux-amd64.deb.new\n" >> "$FS/ids"; echo junk > "$FS/data/200"'
FAKE_RELEASES="$tag" FAKE_API_ERROR=assets publish_only
check "leftovers and an unreadable asset list: fails before any write" '[[ $status -ne 0 && $(writes) -eq 0 ]]'

# --- a build without the Flatpak (its job failed; release.yml sets DW_FLATPAK_MISSING=1): a keyless candidate and
# main publish the six other files, say so in the notes and on `continuous` retire the old generation's Flatpak.
# A stable tag, a signed candidate and any other missing file are refused.
FP=linux-x86_64.flatpak
FPC=dashpay-desktop-continuous-$FP
FP_NOTE="The Linux Flatpak is missing from this build"
no_flatpak() { # no_flatpak SRC DST [SUFFIX]: SRC's files without the one ending in SUFFIX (the Flatpak), and their SHA256SUMS
  rm -rf "$2"; cp -R "$1" "$2"; rm -f "$2"/*-"${3:-$FP}" "$2/SHA256SUMS" "$2/SHA256SUMS.asc"
  (cd "$2" && sha256sum dashpay-desktop-* > SHA256SUMS)
}
notes_sum() { sha256sum < "$here/../../docs/release/0.1.0-notes.md" | cut -d' ' -f1; }
notes_before=$(notes_sum)
tag_bundles 0.1.0-rc.1; no_flatpak "$work/tagdist" "$work/nofp"; fs_reset
DIST=$work/nofp DW_FLATPAK_MISSING=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "no Flatpak, release candidate: publishes the six files and SHA256SUMS (7 assets) as a prerelease" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 7 && ! -e "$OUT/attest/dashpay-desktop-0.1.0-rc.1-$FP" ]] && log_has "release create v0.1.0-rc.1 " && log_has "--prerelease" && ! log_has "$FP"'
check "no Flatpak, release candidate: a ::warning:: in the run" 'grep -qF "::warning::v0.1.0-rc.1 publishes without the Linux Flatpak" "$work/prep.out"'
check "no Flatpak, release candidate: the notes are the notes file plus one line naming the missing Flatpak; the file is unchanged" \
  'log_has "--notes-file $OUT/release-notes.md" && sed "\$d" "$OUT/release-notes.md" | sed "\$d" | cmp -s - "$here/../../docs/release/0.1.0-notes.md" && tail -n 1 "$OUT/release-notes.md" | grep -qF "$FP_NOTE" && [[ $(notes_sum) == "$notes_before" ]]'
DIST=$work/nofp DW_FLATPAK_MISSING=1 FAKE_RELEASES=v0.1.0-rc.1 FAKE_ASSET_COUNT=7 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "no Flatpak, release candidate, rerun: the complete 7-asset release is left as it is" '[[ $status -eq 0 ]] && ! log_has "release create"'
fs_reset
DIST=$work/tagdist FAKE_RELEASES=v0.1.0-rc.1 FAKE_ASSET_COUNT=7 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "the Flatpak back on a rerun over the 7-asset release: refused, never added, with a hint to publish the next build" \
  '[[ $status -ne 0 && $(writes) -eq 0 ]] && ! log_has "release create" && grep -qF "publish the next build instead" "$work/pub.out"'
fs_reset
DIST=$work/nofp run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "no Flatpak without DW_FLATPAK_MISSING=1 (the flatpak job did not fail): refused"
no_flatpak "$work/tagdist" "$work/nodeb" linux-amd64.deb; fs_reset
DIST=$work/nodeb DW_FLATPAK_MISSING=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "six files with the .deb missing instead of the Flatpak: refused"
check "the refusal names the missing file" 'grep -qF "without dashpay-desktop-0.1.0-rc.1-linux-amd64.deb" "$work/prep.out"'
no_flatpak "$work/tagdist" "$work/nosbom" sbom-npm.cdx.json; fs_reset
DIST=$work/nosbom DW_FLATPAK_MISSING=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "six files with an SBOM missing instead of the Flatpak: refused"
cp "$work/nofp/SHA256SUMS" "$work/nofp.sums"; (cd "$work/tagdist" && sha256sum dashpay-desktop-*) > "$work/nofp/SHA256SUMS"; fs_reset
DIST=$work/nofp DW_FLATPAK_MISSING=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "no Flatpak, but a SHA256SUMS that still lists one: refused"
cp "$work/nofp.sums" "$work/nofp/SHA256SUMS"
no_flatpak "$work/nofp" "$work/five" linux-amd64.deb; fs_reset
DIST=$work/five DW_FLATPAK_MISSING=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "five files (the Flatpak and the .deb missing): refused"
fs_reset
DIST=$work/nofp DW_FLATPAK_MISSING=1 DW_SIGN_RC=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "no Flatpak, signed release candidate (DW_SIGN_RC=1): refused"
fs_reset
DIST=$work/tagdist DW_FLATPAK_MISSING=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "seven files (DW_FLATPAK_MISSING=1 or not): 8 assets with the Flatpak, notes file as it is, no warning" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 8 && -f "$OUT/release-notes.md" ]] && log_has "release create v0.1.0-rc.1 " && log_has "$FP" && log_has "--notes-file $OUT/release-notes.md" && cmp -s "$OUT/release-notes.md" "$here/../../docs/release/0.1.0-notes.md" && ! grep -qF "::warning::" "$work/prep.out"'
tag_bundles 0.1.0; no_flatpak "$work/tagdist" "$work/nofp"; fs_reset
DIST=$work/nofp DW_FLATPAK_MISSING=1 DW_ALLOW_UNSIGNED_STABLE=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "no Flatpak, stable tag (even with DW_ALLOW_UNSIGNED_STABLE=1): refused, the Flatpak stays required"
check "the stable refusal says only a keyless candidate or main publishes without it" 'grep -qF "only a keyless release candidate or main publishes without it" "$work/prep.out"'
fs_reset
DIST=$work/nofp DW_FLATPAK_MISSING=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "no Flatpak, stable tag (fail-closed default): refused"

# main without the Flatpak: the first publish
no_flatpak "$dist" "$work/maindist6"; fs_reset; unset FAKE_CONT_RELEASE
DIST=$work/maindist6 DW_FLATPAK_MISSING=1 run push refs/heads/main "$c2" "$ver"
check "no Flatpak, main: immutable prerelease and continuous with the six files, both notes naming the missing Flatpak" \
  '[[ $status -eq 0 && $(wc -l < "$OUT/continuous/SHA256SUMS") -eq 6 && ! -e "$OUT/continuous/$FPC" ]] && log_has "release create $tag " && log_has "release create continuous " && ! log_has "$FP" && [[ $(grep -cF "$FP_NOTE" "$LOG") -eq 2 ]]'
# gen_of, with GEN_FLATPAK_OPTIONAL=1: a generation may lack the Flatpak if its SHA256SUMS does not list it
gen_fp() {
  if [[ -z "$(body "$FPC")" ]] && ! body SHA256SUMS | grep -qF " $FPC"; then echo "$(GEN_NO_FLATPAK=1 gen_of)-nofp"; else gen_of; fi
}
# the old generation has the Flatpak, the new one none (seed_old), and the reverse (SEED_NO_FLATPAK)
seed_nofp() {
  seed_old
  local id; id=$(awk -F'\t' -v n="$FPC" '$2==n{print $1}' "$FS/ids")
  awk -F'\t' -v id="$id" '$1!=id' "$FS/ids" > "$FS/ids.t" && mv "$FS/ids.t" "$FS/ids"; rm -f "$FS/data/$id"
  local sid; sid=$(awk -F'\t' '$2=="SHA256SUMS"{print $1}' "$FS/ids")
  awk -v n="$FPC" '$2!=n' "$FS/data/$sid" > "$FS/data/$sid.t" && mv "$FS/data/$sid.t" "$FS/data/$sid"
}
seed_old
DIST=$work/maindist6 DW_FLATPAK_MISSING=1 run push refs/heads/main "$c2" "$ver"
check "no Flatpak, main over a generation with one: ends as the new six-file generation, the old Flatpak retired, nothing left over" \
  '[[ $status -eq 0 && $(gen_fp) == new-nofp && $(leftovers) -eq 0 && -z "$(body "$FPC")" ]] && meta_ok new && grep -qF "$FP_NOTE" "$FS/notes"'
check "no Flatpak, main: the old Flatpak is retired after the binaries and before SHA256SUMS" \
  '[[ $(line_of "name=$FPC.old") -gt $(line_of "name=dashpay-desktop-continuous-linux-amd64.deb.old") && $(line_of "name=$FPC.old") -lt $(line_of "name=SHA256SUMS.old") ]]'
seed_nofp
DIST=$work/maindist6 DW_FLATPAK_MISSING=1 run push refs/heads/main "$c2" "$ver"
check "no Flatpak, main over a generation without one: ends as the new six-file generation" \
  '[[ $status -eq 0 && $(gen_fp) == new-nofp && $(leftovers) -eq 0 ]] && meta_ok new'
seed_nofp
run push refs/heads/main "$c2" "$ver"
check "seven files, main over a generation without the Flatpak: adds it, ends as the complete new generation" \
  '[[ $status -eq 0 && $(gen_of) == new && $(leftovers) -eq 0 && -n "$(body "$FPC")" ]] && meta_ok new'
seed_old
DIST=$work/maindist6 DW_FLATPAK_MISSING=1 FAKE_RELEASES="$tag" FAKE_ASSET_COUNT=7 DRY_RUN=1 run push refs/heads/main "$c2" "$ver"
check "no Flatpak, main, dry run: names the Flatpak's retirement and writes nothing" '[[ $status -eq 0 && $(writes) -eq 0 ]] && grep -qF "rename $FPC to $FPC.old" "$work/pub.out"'
# faults at every write of both kinds of change: the end state (after the next run, for an outage or a kill) is one
# whole generation, with or without the Flatpak as its SHA256SUMS says, with no stray Flatpak
if [[ "${DW_TEST_FAST:-}" != 1 ]]; then
fp_matrix() { # fp_matrix LABEL SEED DIST OLD NEW [env...]: the fault matrix of one update from generation OLD to NEW
  local label=$1 seed=$2 d=$3 og=$4 ng=$5 total_fp mode k s1 g1 g2 bad e; shift 5
  export DIST=$d FAKE_RELEASES="$tag"; for e in "$@"; do export "${e?}"; done
  $seed
  run push refs/heads/main "$c2" "$ver"
  total_fp=$(writes)
  for mode in once lateerr outage kill killafter; do
    bad=0
    for ((k = 1; k <= total_fp; k++)); do
      $seed
      FAKE_FAIL_AT=$k FAKE_FAIL_MODE=$mode publish_only; s1=$status
      g1=$(gen_fp)
      if [[ $mode == once || $mode == lateerr ]]; then
        if [[ $s1 -eq 0 ]]; then [[ $g1 == "$ng" ]] && meta_ok new || { echo "  $label $mode@$k: exit 0 but $g1"; bad=1; }
        else [[ $g1 == "$og" && $(leftovers) -eq 0 ]] && meta_ok old || { echo "  $label $mode@$k: exit $s1, state $g1, leftovers $(leftovers)"; bad=1; }; fi
      else
        FAKE_UPLOAD_FAIL=1 publish_only
        g2=$(gen_fp)
        [[ $status -ne 0 && ( $g2 == "$og" || $g2 == "$ng" ) && $(leftovers) -eq 0 ]] && meta_ok "${g2%-nofp}" ||
          { echo "  $label $mode@$k: recovery alone: exit $status, state $g2, leftovers $(leftovers)"; bad=1; }
        publish_only
        [[ $status -eq 0 && $(gen_fp) == "$ng" && $(leftovers) -eq 0 ]] && meta_ok new ||
          { echo "  $label $mode@$k: next run exit $status, state $(gen_fp), leftovers $(leftovers)"; bad=1; }
      fi
    done
    check "$label: faults ($mode) at each of the $total_fp writes end in one whole generation, no stray Flatpak" '[[ $bad -eq 0 ]]'
  done
  export DIST=$dist; unset FAKE_RELEASES; for e in "$@"; do unset "${e%%=*}"; done
}
fp_matrix "no Flatpak over one" seed_old "$work/maindist6" old new-nofp DW_FLATPAK_MISSING=1 FAKE_ASSET_COUNT=7
fp_matrix "the Flatpak back over none" seed_nofp "$dist" old-nofp new
# A fault in the rollback or the recovery itself: a failure at write k whose rollback then fails at k+1, and a kill
# at k whose recovery then fails to delete the Flatpak once. The run after must still repair it.
fp_double() { # fp_double LABEL SEED DIST OLD NEW [env...]
  local label=$1 seed=$2 d=$3 og=$4 ng=$5 total_fp k g bad=0 e how; shift 5
  export DIST=$d FAKE_RELEASES="$tag"; for e in "$@"; do export "${e?}"; done
  $seed; run push refs/heads/main "$c2" "$ver"; total_fp=$(writes)
  for ((k = 1; k <= total_fp; k++)); do
    for how in multi kill; do
      $seed
      if [[ $how == multi ]]; then FAKE_FAIL_AT="$k $((k + 1))" FAKE_FAIL_MODE=multi publish_only
      else FAKE_FAIL_AT=$k FAKE_FAIL_MODE=killafter publish_only; FAKE_FAIL_DELETE=$FPC FAKE_UPLOAD_FAIL=1 publish_only; fi
      FAKE_UPLOAD_FAIL=1 publish_only
      g=$(gen_fp)
      [[ ( $g == "$og" || $g == "$ng" ) && $(leftovers) -eq 0 ]] && meta_ok "${g%-nofp}" ||
        { echo "  $label $how@$k: the repair alone: exit $status, state $g, leftovers $(leftovers)"; bad=1; }
      publish_only
      [[ $status -eq 0 && $(gen_fp) == "$ng" && $(leftovers) -eq 0 ]] && meta_ok new ||
        { echo "  $label $how@$k: next run exit $status, state $(gen_fp), leftovers $(leftovers)"; bad=1; }
    done
  done
  check "$label: a fault in the rollback (at k, k+1) or in the recovery (a lost Flatpak delete) is repaired by the next run, at each of the $total_fp writes" '[[ $bad -eq 0 ]]'
  export DIST=$dist; unset FAKE_RELEASES; for e in "$@"; do unset "${e%%=*}"; done
}
fp_double "no Flatpak over one" seed_old "$work/maindist6" old new-nofp DW_FLATPAK_MISSING=1 FAKE_ASSET_COUNT=7
fp_double "the Flatpak back over none" seed_nofp "$dist" old-nofp new
fi
export DIST=$dist

# --- the phone test builds (release.yml android, android-sign, ios): a keyless candidate publishes the signed APK and the
# unsigned IPA with an install section in its notes, names each one that is missing and why, and nothing else takes them.
APK_CERT=$(printf '%064x' 3054)
phone_dist() { # phone_dist SRC DST VERSION [apk] [ipa] [extra-name...]: SRC plus those phone files, and their SHA256SUMS
  local src=$1 dst=$2 v=$3 x
  shift 3
  rm -rf "$dst"; cp -R "$src" "$dst"; rm -f "$dst/SHA256SUMS"
  for x in "$@"; do
    case "$x" in
      apk) echo apk > "$dst/dashpay-mobile-$v-android-arm64.apk"; echo '{}' > "$dst/dashpay-mobile-$v-android-sbom-gradle.cdx.json" ;;
      apk-only) echo apk > "$dst/dashpay-mobile-$v-android-arm64.apk" ;;
      ipa) echo ipa > "$dst/dashpay-mobile-$v-ios-arm64.ipa" ;;
      *) echo other > "$dst/$x" ;;
    esac
  done
  (cd "$dst" && sha256sum dashpay-* > SHA256SUMS)
}
APK=dashpay-mobile-0.1.0-rc.1-android-arm64.apk
APK_SBOM=dashpay-mobile-0.1.0-rc.1-android-sbom-gradle.cdx.json
IPA=dashpay-mobile-0.1.0-rc.1-ios-arm64.ipa
notes_before=$(notes_sum)
tag_bundles 0.1.0-rc.1; phone_dist "$work/tagdist" "$work/ph" 0.1.0-rc.1 apk ipa; fs_reset
DIST=$work/ph DW_ANDROID_CERT_SHA256=$APK_CERT run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "phone builds, candidate: the APK and the IPA are published and attested with the rest (11 assets), as a prerelease" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 11 && -f "$OUT/attest/$APK" && -f "$OUT/attest/$APK_SBOM" && -f "$OUT/attest/$IPA" ]] && log_has "release create v0.1.0-rc.1 " && log_has "$OUT/attest/$APK" && log_has "$OUT/attest/$IPA" && log_has "--prerelease"'
check "phone builds, candidate: the notes are the notes file plus an install section with the APK certificate; the file is unchanged" \
  'log_has "--notes-file $OUT/release-notes.md" && head -n "$(wc -l < "$here/../../docs/release/0.1.0-notes.md")" "$OUT/release-notes.md" | cmp -s - "$here/../../docs/release/0.1.0-notes.md" && grep -qF "## Phone test builds" "$OUT/release-notes.md" && grep -qF "$APK_CERT" "$OUT/release-notes.md" && grep -qF "/releases/download/v0.1.0-rc.1/$APK)" "$OUT/release-notes.md" && grep -qF "/releases/download/v0.1.0-rc.1/$IPA)" "$OUT/release-notes.md" && grep -qF "unsigned" "$OUT/release-notes.md" && [[ $(notes_sum) == "$notes_before" ]]'
workflows=$here/../../.github/workflows
mobile_guide=$here/../../docs/release/MOBILE-CANDIDATES.md
link=$(sed -n 's/^ *PUBLIC_LINK: //p' "$workflows/ios-testflight.yml")
check "ios-testflight.yml and ios-testflight-testers.yml agree on the public TestFlight link" \
  '[[ -n "$link" && "$link" == "$(sed -n "s/^ *PUBLIC_LINK: //p" "$workflows/ios-testflight-testers.yml")" ]]'
check "MOBILE-CANDIDATES.md uses the ios-testflight.yml link in the installation steps" \
  'grep -qF "<$link>" "$mobile_guide"'
check "MOBILE-CANDIDATES.md uses the ios-testflight.yml link in the TestFlight section" \
  'grep -qF "($link)" "$mobile_guide"'
check "phone builds, candidate: release-publish.sh sends iPhone users to the public TestFlight link of ios-testflight.yml, not to re-signing" \
  'grep -qF "TestFlight, Apple'"'"'s app for test versions: open $link on" "$OUT/release-notes.md" && ! grep -qE "AltStore|re-sign" "$OUT/release-notes.md"'
check "phone builds, candidate: the notes say these are test builds that open mainnet, and never that the app ran on a device" \
  'grep -qF "for testers only" "$OUT/release-notes.md" && grep -qF "opens mainnet" "$OUT/release-notes.md" && grep -qF "tested it on the iOS simulator only" "$OUT/release-notes.md" && ! grep -qF "::warning::" "$work/prep.out"'
phone_lines() { [[ $(sed -n '/^## Phone test builds$/,$p' "$OUT/release-notes.md" | grep -c .) -eq $1 ]]; }
check "phone builds, candidate: the phone section has one line per paragraph and item (GitHub shows every line break)" 'phone_lines 4'
DIST=$work/ph DW_ANDROID_CERT_SHA256=$APK_CERT FAKE_RELEASES=v0.1.0-rc.1 FAKE_ASSET_COUNT=11 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "phone builds, candidate, rerun: the complete 11-asset release is left as it is" '[[ $status -eq 0 ]] && ! log_has "release create"'
fs_reset
DIST=$work/ph run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "an APK without its certificate SHA-256 (DW_ANDROID_CERT_SHA256): refused"
DIST=$work/ph DW_ANDROID_CERT_SHA256=$(tr a-f A-F <<<"$APK_CERT") run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "an APK certificate SHA-256 that is not 64 lowercase hex digits: refused"
DIST=$work/ph DW_ANDROID_CERT_SHA256=$APK_CERT DW_ANDROID_MISSING=failed run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "an APK that DW_ANDROID_MISSING says is missing: refused"
DIST=$work/ph DW_ANDROID_CERT_SHA256=$APK_CERT DW_IOS_MISSING=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "an IPA that DW_IOS_MISSING says is missing: refused"
phone_dist "$work/tagdist" "$work/ph-ipa" 0.1.0-rc.1 ipa; fs_reset
DIST=$work/ph-ipa DW_ANDROID_MISSING=unconfigured run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "no candidate Android key: the IPA alone (9 assets), a ::warning::, and the notes say the key is not configured" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 9 && ! -e "$OUT/attest/$APK" ]] && ! log_has "$APK" && grep -qF "::warning::v0.1.0-rc.1 publishes no Android APK: the candidate signing key is not configured" "$work/prep.out" && grep -qF "no APK in this candidate. The candidate signing key is not configured" "$OUT/release-notes.md" && grep -qF "/$IPA)" "$OUT/release-notes.md" && phone_lines 4'
fs_reset
DIST=$work/ph-ipa DW_ANDROID_MISSING=failed run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "a failed Android build or signing: the IPA alone, and the notes say the job failed" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 9 ]] && grep -qF "no APK in this candidate: its build or signing job failed" "$OUT/release-notes.md" && phone_lines 4'
fs_reset
DIST=$work/ph-ipa run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "the IPA without an Android verdict: published, the notes name only what is there" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 9 ]] && ! grep -qF "**Android**" "$OUT/release-notes.md" && grep -qF "**iOS**" "$OUT/release-notes.md" && phone_lines 3'
phone_dist "$work/tagdist" "$work/ph-apk" 0.1.0-rc.1 apk; fs_reset
DIST=$work/ph-apk DW_ANDROID_CERT_SHA256=$APK_CERT DW_IOS_MISSING=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "a failed iOS build: the APK and its SBOM (10 assets), a ::warning::, and the notes say the iOS job failed" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 10 && ! -e "$OUT/attest/$IPA" ]] && grep -qF "::warning::v0.1.0-rc.1 publishes no iOS IPA" "$work/prep.out" && grep -qF "no IPA in this candidate: its build job failed" "$OUT/release-notes.md" && grep -qF "testflight.apple.com/join/" "$OUT/release-notes.md" && grep -qF "$APK_CERT" "$OUT/release-notes.md" && phone_lines 4'
fs_reset
DIST=$work/tagdist DW_ANDROID_MISSING=unconfigured DW_IOS_MISSING=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "neither phone file: the eight desktop assets, and the notes name both missing files" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 8 ]] && grep -qF "candidate signing key is not configured" "$OUT/release-notes.md" && grep -qF "no IPA in this candidate" "$OUT/release-notes.md" && phone_lines 4'
no_flatpak "$work/tagdist" "$work/nofp"; phone_dist "$work/nofp" "$work/ph-nofp" 0.1.0-rc.1 apk ipa; fs_reset
DIST=$work/ph-nofp DW_FLATPAK_MISSING=1 DW_ANDROID_CERT_SHA256=$APK_CERT run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "no Flatpak, both phone files: 6 + 3 files and SHA256SUMS (10 assets); the notes have the Flatpak line and the phone section" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 10 ]] && grep -qF "$FP_NOTE" "$OUT/release-notes.md" && grep -qF "## Phone test builds" "$OUT/release-notes.md"'

# --- GitHub refuses a release body over 125,000 characters (HTTP 422: v1.0.0-rc.62 published nothing). A candidate's body is
# its notes file plus what the run above added (the Flatpak line and the phone section, the most a build adds). Every
# docs/release/*-notes.md stays at or under notes_cap, and what a build adds fits in the rest, with 500 characters to spare
# for the real repository, tag and file names. Pull requests that change a notes file run this (release.yml paths).
body_limit=125000 notes_cap=121000
chars() { python3 -I -c 'import sys; print(len(open(sys.argv[1], encoding="utf-8", newline="").read()))' "$1"; }
added=$(( $(chars "$OUT/release-notes.md") - $(chars "$here/../../docs/release/0.1.0-notes.md") ))
check "the Flatpak line and the phone section add $added characters: they fit beside a notes file of $notes_cap" \
  '(( added > 0 && notes_cap + added + 500 <= body_limit ))'
for notes_file in "$here/../../docs/release/"*-notes.md; do
  nc=$(chars "$notes_file")
  check "docs/release/${notes_file##*/} is $nc characters, at most $notes_cap" '(( nc <= notes_cap ))'
  if (( nc > notes_cap )); then
    echo "     docs/release/${notes_file##*/} is $nc characters. GitHub refuses a release body over $body_limit, and a candidate's" \
      "body adds up to $added more: keep the file at $notes_cap or less by moving older entries to another file (as" \
      "docs/release/1.0.0-rc-fixes.md) linked by its full URL." >&2
  fi
done
# release-publish.sh counts characters, not bytes, of the body it would create, and refuses one over the limit in prepare
# (before anything is attested) and in publish (before the release is created). A copy of it in a tree with a large notes file:
bigroot=$work/bigroot
mkdir -p "$bigroot/ci/github" "$bigroot/docs/release"
cp "$here/release-publish.sh" "$bigroot/ci/github/"
big_notes() { python3 -I -c 'import sys; open(sys.argv[1], "w", encoding="utf-8").write("\u00e9" * (int(sys.argv[2]) - 1) + "\n")' "$bigroot/docs/release/0.1.0-notes.md" "$1"; }
big_notes "$body_limit"; fs_reset
publish_sh=$bigroot/ci/github/release-publish.sh DIST=$work/tagdist run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "a notes file of exactly 125,000 characters (250,000 bytes) and nothing added: published with it" \
  '[[ $status -eq 0 ]] && log_has "release create v0.1.0-rc.1 " && cmp "$OUT/release-notes.md" "$bigroot/docs/release/0.1.0-notes.md"'
fs_reset
publish_sh=$bigroot/ci/github/release-publish.sh DIST=$work/ph-nofp DW_FLATPAK_MISSING=1 DW_ANDROID_CERT_SHA256=$APK_CERT run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "the same notes with the Flatpak line and the phone section: prepare refuses it before anything is staged or written, naming the size" \
  '[[ $status -ne 0 && ! -s "$LOG" && ! -e "$OUT/attest" ]] && grep -qF "release body (docs/release/0.1.0-notes.md and the sections this build adds) is $((body_limit + added)) characters, over GitHub'"'"'s limit of $body_limit" "$work/prep.out"'
big_notes 100; fs_reset
export VERSION=0.1.0-rc.1 GITHUB_EVENT_NAME=push GITHUB_REF=refs/tags/v0.1.0-rc.1 GITHUB_SHA=$c2
DIST=$work/ph-nofp DW_FLATPAK_MISSING=1 DW_ANDROID_CERT_SHA256=$APK_CERT "$bigroot/ci/github/release-publish.sh" prepare > "$work/prep.out" 2>&1 || true
big_notes "$body_limit"; : > "$LOG"
DIST=$work/ph-nofp DW_FLATPAK_MISSING=1 DW_ANDROID_CERT_SHA256=$APK_CERT publish_sh=$bigroot/ci/github/release-publish.sh publish_only
check "notes that grew past the limit after prepare: publish refuses them before the release is created" \
  '[[ $status -ne 0 && $(writes) -eq 0 ]] && ! log_has "release create" && grep -qF "over GitHub'"'"'s limit of $body_limit" "$work/pub.out"'
unset publish_sh
phone_dist "$work/nofp" "$work/ph-nofp-bad" 0.1.0-rc.1 apk ipa; (cd "$work/ph-nofp-bad" && sha256sum dashpay-desktop-* > SHA256SUMS); fs_reset
DIST=$work/ph-nofp-bad DW_FLATPAK_MISSING=1 DW_ANDROID_CERT_SHA256=$APK_CERT run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "no Flatpak, and a SHA256SUMS that leaves the phone files out: refused"
phone_dist "$work/tagdist" "$work/ph-bad" 0.1.0-rc.1 apk ipa; (cd "$work/ph-bad" && sha256sum dashpay-desktop-* "$IPA" > SHA256SUMS); fs_reset
DIST=$work/ph-bad DW_ANDROID_CERT_SHA256=$APK_CERT run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "a SHA256SUMS that leaves the APK out: refused"
phone_dist "$work/tagdist" "$work/ph-nosbom" 0.1.0-rc.1 apk-only ipa; fs_reset
DIST=$work/ph-nosbom DW_ANDROID_CERT_SHA256=$APK_CERT run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "an APK without its Gradle SBOM: refused"
phone_dist "$work/tagdist" "$work/ph-sbom" 0.1.0-rc.1 ipa "$APK_SBOM"; fs_reset
DIST=$work/ph-sbom DW_ANDROID_MISSING=unconfigured run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "the Gradle SBOM without its APK: refused"
phone_dist "$work/tagdist" "$work/ph-x86" 0.1.0-rc.1 ipa dashpay-mobile-0.1.0-rc.1-android-x86_64.apk; fs_reset
DIST=$work/ph-x86 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "a phone file other than the arm64 APK and IPA: refused"
phone_dist "$work/tagdist" "$work/ph-old" 0.1.0-rc.1 dashpay-mobile-0.1.0-rc.0-ios-arm64.ipa; fs_reset
DIST=$work/ph-old run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "a phone file of another version: refused"
DIST=$work/tagdist DW_ANDROID_MISSING=lost run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "DW_ANDROID_MISSING other than unconfigured or failed: refused"
DIST=$work/tagdist DW_IOS_MISSING=yes run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "DW_IOS_MISSING other than 1: refused"
DIST=$work/ph DW_ANDROID_CERT_SHA256=$APK_CERT DW_SIGN_RC=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "phone builds on a signed candidate (DW_SIGN_RC=1): refused"
tag_bundles 0.1.0; phone_dist "$work/tagdist" "$work/ph-stable" 0.1.0 apk ipa; fs_reset
DIST=$work/ph-stable DW_ALLOW_UNSIGNED_STABLE=1 DW_ANDROID_CERT_SHA256=$APK_CERT run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "phone builds on a stable tag (even an unsigned override): refused"
check "the stable refusal says phone builds belong to a keyless candidate" 'grep -qF "belong to a keyless release candidate only" "$work/prep.out"'
DIST=$work/tagdist DW_ALLOW_UNSIGNED_STABLE=1 DW_IOS_MISSING=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "DW_IOS_MISSING on a stable tag: refused"
phone_dist "$dist" "$work/ph-main" "$ver" ipa; fs_reset; unset FAKE_CONT_RELEASE
DIST=$work/ph-main run push refs/heads/main "$c2" "$ver"
refused "phone builds on a push to main: refused"
DIST=$dist DW_ANDROID_MISSING=unconfigured run push refs/heads/main "$c2" "$ver"
refused "DW_ANDROID_MISSING on a push to main: refused"
DIST=$work/ph-main run workflow_dispatch refs/heads/main "$c2" "$ver"
refused "a dispatch with the IPA publishes nothing"

# --- a stable release's update files: the macOS app archive and the owner-signed stable update manifest, published
# with the release (immutable releases take no later upload; docs/release/STABLE-UPDATES.md), and only on the signed
# path, where release-attach.sh verified them. A stable release never carries latest.json.
app_archive() { # dir version: the app archive alone
  rm -rf "$1"; mkdir -p "$1"
  printf 'the notarized app archive of %s\n' "$2" > "$1/dashpay-desktop-$2-macos-universal.app.tar.gz"
}
stable_feed() { # dir version [other files...]: the app archive, the manifest pair, and the others
  app_archive "$1" "$2"
  printf '{"version":"%s"}\n' "$2" > "$1/stable-update.json"
  printf -- '-----BEGIN PGP SIGNATURE-----\nmanifest\n-----END PGP SIGNATURE-----\n' > "$1/stable-update.json.asc"
  local f; for f in "${@:3}"; do printf '{}\n' > "$1/$f"; done
}
stable_feed "$work/fout" 0.1.0
tag_bundles 0.1.0; fs_reset
FEED=$work/fout DIST=$work/tagdist DW_ALLOW_UNSIGNED_STABLE=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "an unsigned stable release (DW_ALLOW_UNSIGNED_STABLE=1) with the update files is refused: only the signed path verifies them"
check "  ... and says why" 'grep -q "only with verified signatures" "$work/prep.out"'
fs_reset
FEED=$work/empty-feed DIST=$work/tagdist DW_ALLOW_UNSIGNED_STABLE=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
check "tag v0.1.0 without update files (DW_ALLOW_UNSIGNED_STABLE=1): the 8 assets, never Latest" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 8 ]] && ! log_has "app.tar.gz" && ! log_has "stable-update" && log_has "--latest=false"'
stable_feed "$work/fout-latest" 0.1.0 latest.json; fs_reset
FEED=$work/fout-latest DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "a stable release with latest.json (0.3.0 installs trust a compromised key for it) is refused"
check "  ... and says why" 'grep -q "never carries one" "$work/prep.out"'
rm -rf "$work/fout-latest-only"; mkdir -p "$work/fout-latest-only"; printf '{}\n' > "$work/fout-latest-only/latest.json"; fs_reset
FEED=$work/fout-latest-only DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "a stable release with latest.json alone is refused"
cp -R "$work/tagdist" "$work/tagdist-latest"; printf '{}\n' > "$work/tagdist-latest/latest.json"; fs_reset
FEED=$work/fout DIST=$work/tagdist-latest run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "a stable release with latest.json in DIST is refused"
app_archive "$work/fout-noman" 0.1.0; fs_reset
FEED=$work/fout-noman DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "a stable feed without the stable update manifest is refused"
stable_feed "$work/fout-halfman" 0.1.0; rm "$work/fout-halfman/stable-update.json.asc"; fs_reset
FEED=$work/fout-halfman DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "a stable feed with the manifest but not its signature is refused"
stable_feed "$work/fout-extra" 0.1.0 other.json; fs_reset
FEED=$work/fout-extra DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "a stable feed with anything beside the app archive and the manifest pair is refused"
stable_feed "$work/fout-old" 0.0.9; fs_reset
FEED=$work/fout-old DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0; refused "another version's app archive is refused"
# a candidate feed that reaches the publish job must pin the candidate's exact platforms and URLs
app_archive "$work/fout" 0.1.0-rc.1
jq -n '{version: "0.1.0-rc.1", platforms: {a: {url: "https://github.com/o/r/releases/download/v0.1.0-rc.1/x"}, b: {url: "https://github.com/o/r/releases/download/v0.1.0-rc.1/x"}, c: {url: "https://github.com/o/r/releases/download/v0.1.0-rc.1/x"}, d: {url: "https://github.com/o/r/releases/download/v0.1.0-rc.1/x"}}}' > "$work/fout/latest.json"
tag_bundles 0.1.0-rc.1; fs_reset
FEED=$work/fout DIST=$work/tagdist run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1; refused "a release candidate's feed that does not pin the exact platforms and URLs is refused"
fs_reset; unset FAKE_CONT_RELEASE
FEED=$work/fout run push refs/heads/main "$c2" "$ver";                              refused "main never publishes a feed"
tag_bundles 0.1.0; fs_reset

# --- the candidate update feed: sign-rc-feed.sh (minisign-sign.py) signs it with a throwaway candidate key in a copy
# of the tree (the scripts pin rust/crates/dw-app/dashpay-desktop-rc-updater.pub next to them), and release-publish.sh
# adds it to the candidate's release and moves candidate/latest.json on the branch update-feed to it, never back.
rcroot=$work/rcroot
mkdir -p "$rcroot/ci/github" "$rcroot/ci/release" "$rcroot/rust/crates/dw-app"
cp "$here/release-publish.sh" "$here/verify-minisign.py" "$rcroot/ci/github/"
cp "$here/../release/sign-rc-feed.sh" "$here/../release/minisign-sign.py" "$rcroot/ci/release/"
cp "$here/../../rust/crates/dw-app/tauri.conf.json" "$rcroot/rust/crates/dw-app/"
python3 -I - "$work/rckeys" "$here" <<'PY'
# Throwaway keys in the Tauri CLI's format (scrypt-encrypted minisign secret key boxes, the CLI's opslimit and
# memlimit), made for this run only.
import base64, hashlib, importlib.util, os, sys
from pathlib import Path
sys.dont_write_bytecode = True
out, here = Path(sys.argv[1]), Path(sys.argv[2])
out.mkdir(parents=True)
spec = importlib.util.spec_from_file_location("ms", here.parent / "release" / "minisign-sign.py")
ms = importlib.util.module_from_spec(spec); spec.loader.exec_module(ms)
def tauri_key(name, password, seed, key_id):
    a = int.from_bytes(hashlib.sha512(seed).digest()[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    pub = ms.encode_point(ms.vm._ed_scalar_mul(ms.vm._B, a))
    sk = seed + pub
    salt, ops, mem = os.urandom(32), 1048576, 33554432
    n, r, p = ms.scrypt_params(ops, mem)
    stream = hashlib.scrypt(password.encode(), salt=salt, n=n, r=r, p=p, maxmem=256 * 1024 * 1024, dklen=104)
    keynum = key_id + sk + hashlib.blake2b(b"Ed" + key_id + sk, digest_size=32).digest()
    raw = b"EdScB2" + salt + ops.to_bytes(8, "little") + mem.to_bytes(8, "little") + bytes(x ^ y for x, y in zip(keynum, stream))
    box = f"untrusted comment: rsign encrypted secret key\n{base64.b64encode(raw).decode()}\n"
    (out / f"{name}.key").write_text(base64.b64encode(box.encode()).decode())
    kid = key_id[::-1].hex().upper()
    pub_box = f"untrusted comment: minisign public key: {kid}\n{base64.b64encode(b'Ed' + key_id + pub).decode()}\n"
    (out / f"{name}.pub").write_text(base64.b64encode(pub_box.encode()).decode())
tauri_key("candidate", "test-password", bytes(range(100, 132)), bytes.fromhex("0102030405060708"))
tauri_key("stranger", "test-password", bytes(range(140, 172)), bytes.fromhex("1112131415161718"))
PY
cp "$work/rckeys/candidate.pub" "$rcroot/rust/crates/dw-app/dashpay-desktop-rc-updater.pub"
rcv=0.1.0-rc.3
tag_bundles "$rcv"
printf 'the notarized app archive of %s\n' "$rcv" > "$work/rc-mac.app.tar.gz"
mkdir -p "$work/rc-mac"; cp "$work/rc-mac.app.tar.gz" "$work/rc-mac/dashpay-desktop-$rcv-macos-universal.app.tar.gz"
sign_rc() { # sign_rc KEY PASSWORD VERSION OUT [extra env...]: sets $srs
  local key=$1 pw=$2 v=$3 o=$4; shift 4
  rm -rf "$o"; srs=0
  env "$@" DASHPAY_DESKTOP_RC_UPDATER_KEY="$(cat "$work/rckeys/$key.key")" DASHPAY_DESKTOP_RC_UPDATER_KEY_PASSWORD="$pw" \
    "$rcroot/ci/release/sign-rc-feed.sh" --version "$v" --dist-dir "$work/tagdist" \
    --mac-archive "$work/rc-mac/dashpay-desktop-$v-macos-universal.app.tar.gz" --out-dir "$o" --repo dashpay/dashpay-desktop > "$work/sign-rc.out" 2>&1 || srs=$?
}
sign_rc candidate test-password "$rcv" "$work/rcfeed"
check "sign-rc-feed: signs the AppImage, the installer and the notarized app archive into a verified latest.json on the candidate's own URLs" \
  '[[ $srs -eq 0 && $(ls "$work/rcfeed" | wc -l) -eq 2 ]] && cmp -s "$work/rc-mac.app.tar.gz" "$work/rcfeed/dashpay-desktop-$rcv-macos-universal.app.tar.gz" && jq -e --arg v "$rcv" ".version == \$v and .platforms[\"linux-x86_64-appimage\"].url == (\"https://github.com/dashpay/dashpay-desktop/releases/download/v\" + \$v + \"/dashpay-desktop-\" + \$v + \"-linux-x86_64.AppImage\") and .platforms[\"darwin-aarch64-app\"].signature == .platforms[\"darwin-x86_64-app\"].signature" "$work/rcfeed/latest.json" > /dev/null && grep -q "verified all 4 platform signatures" "$work/sign-rc.out" && ! ls "$work/tagdist" | grep -q "\.sig$"'
feed_url_rc=0
python3 -I - "$work/rcfeed/latest.json" "$here/../../rust/crates/dw-app/src/updates.rs" > "$work/rc-feed-url.out" 2>&1 <<'PY' || feed_url_rc=$?
import json, re, sys
from pathlib import Path
feed = json.loads(Path(sys.argv[1]).read_text())
source = Path(sys.argv[2]).read_text()
match = re.search(r'const RELEASES_DOWNLOAD:\s*&str\s*=\s*"([^"]+)"', source)
assert match, "RELEASES_DOWNLOAD not found"
prefix = match.group(1)
urls = [platform["url"] for platform in feed["platforms"].values()]
assert urls and all(url.startswith(prefix) for url in urls), (prefix, urls)
PY
check "sign-rc-feed: package URL bases match updates.rs RELEASES_DOWNLOAD" '[[ $feed_url_rc -eq 0 ]]'
if [[ $feed_url_rc -ne 0 ]]; then cat "$work/rc-feed-url.out" >&2; fi
check "sign-rc-feed: each signature's trusted comment names the candidate version (requireSignedVersion)" \
  '[[ $(jq -r ".platforms[].signature" "$work/rcfeed/latest.json" | while read -r sg; do base64 -d <<<"$sg" | sed -n 3p; done | grep -cE "[[:space:]]version:$rcv\$") -eq 4 ]]'
check "sign-rc-feed: the key never reaches the output" '! grep -rqF "$(cat "$work/rckeys/candidate.key")" "$work/rcfeed" "$work/sign-rc.out"'
sign_rc candidate wrong-password "$rcv" "$work/rcfeed-bad"
check "sign-rc-feed: a wrong password signs nothing" '[[ $srs -ne 0 && ! -e "$work/rcfeed-bad/latest.json" ]] && grep -q "does not decrypt" "$work/sign-rc.out"'
sign_rc stranger test-password "$rcv" "$work/rcfeed-bad"
check "sign-rc-feed: a key that is not the pinned candidate key signs nothing" '[[ $srs -ne 0 && ! -e "$work/rcfeed-bad/latest.json" ]] && grep -q "is not the pinned key 0807060504030201" "$work/sign-rc.out"'
srs=0; env -u DASHPAY_DESKTOP_RC_UPDATER_KEY "$rcroot/ci/release/sign-rc-feed.sh" --version "$rcv" --dist-dir "$work/tagdist" \
  --mac-archive "$work/rc-mac/dashpay-desktop-$rcv-macos-universal.app.tar.gz" --out-dir "$work/rcfeed-bad" > "$work/sign-rc.out" 2>&1 || srs=$?
check "sign-rc-feed: no key, no feed" '[[ $srs -ne 0 && ! -e "$work/rcfeed-bad/latest.json" ]] && grep -q "is not set" "$work/sign-rc.out"'
tag_bundles 0.1.0; cp "$work/rc-mac.app.tar.gz" "$work/rc-mac/dashpay-desktop-0.1.0-macos-universal.app.tar.gz"
sign_rc candidate test-password 0.1.0 "$work/rcfeed-bad"
check "sign-rc-feed: a stable version gets no candidate feed" '[[ $srs -ne 0 && ! -e "$work/rcfeed-bad/latest.json" ]]'
tag_bundles "$rcv"
cp "$rcroot/rust/crates/dw-app/tauri.conf.json" "$work/rc-tauri.conf.json"
jq --arg k "$(cat "$work/rckeys/candidate.pub")" '.plugins.updater.pubkey = $k' "$work/rc-tauri.conf.json" > "$rcroot/rust/crates/dw-app/tauri.conf.json"
sign_rc candidate test-password "$rcv" "$work/rcfeed-bad"
check "sign-rc-feed: refuses a candidate key that is the stable key of tauri.conf.json" \
  '[[ $srs -ne 0 && ! -e "$work/rcfeed-bad/latest.json" ]] && grep -q "needs a key of its own" "$work/sign-rc.out"'
cp "$work/rc-tauri.conf.json" "$rcroot/rust/crates/dw-app/tauri.conf.json"

# release-publish.sh (the copy that pins the throwaway candidate key)
rc_run() { # rc_run FEED_DIR [env...]: prepare + publish v$rcv from the copied tree
  local fd=$1; shift
  export VERSION=$rcv GITHUB_EVENT_NAME=push GITHUB_REF=refs/tags/v$rcv GITHUB_SHA=$c2
  : > "$LOG"; status=0
  env "$@" FEED="$fd" DIST="$work/tagdist" "$rcroot/ci/github/release-publish.sh" prepare > "$work/prep.out" 2>&1 || status=$?
  [[ $status -ne 0 ]] || { env "$@" FEED="$fd" DIST="$work/tagdist" "$rcroot/ci/github/release-publish.sh" publish > "$work/pub.out" 2>&1 || status=$?; }
}
seed_rc_feed() { # seed_rc_feed VERSION: the feed branch offers VERSION
  fs_reset
  jq -n --arg v "$1" '{version: $v}' > "$FS/feed"
}
feed_version() { jq -r .version "$FS/feed" 2>/dev/null || echo none; }
fs_reset; unset FAKE_CONT_RELEASE
rc_run "$work/rcfeed"
check "rc feed: the candidate's release carries latest.json and the notarized app archive (10 files), a prerelease, never Latest" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 10 && -f "$OUT/attest/latest.json" && -f "$OUT/attest/dashpay-desktop-$rcv-macos-universal.app.tar.gz" ]] && log_has "release create v$rcv " && log_has "--prerelease" && log_has "--latest=false"'
# The default candidate: the update feed and the phone builds together.
rm -rf "$work/tagdist.keep"; cp -R "$work/tagdist" "$work/tagdist.keep"
echo apk > "$work/tagdist/dashpay-mobile-$rcv-android-arm64.apk"
echo '{}' > "$work/tagdist/dashpay-mobile-$rcv-android-sbom-gradle.cdx.json"
echo ipa > "$work/tagdist/dashpay-mobile-$rcv-ios-arm64.ipa"
(cd "$work/tagdist" && sha256sum dashpay-* > SHA256SUMS)
fs_reset; rc_run "$work/rcfeed" DW_ANDROID_CERT_SHA256="$APK_CERT"
check "rc feed and phone builds: the feed, the APK with its SBOM and the IPA (13 files), the feed still verified, the notes with the phone section" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 13 && -f "$OUT/attest/latest.json" && -f "$OUT/attest/dashpay-mobile-$rcv-ios-arm64.ipa" ]] && log_has "release create v$rcv " && cmp -s "$FS/feed" "$OUT/attest/latest.json" && grep -qF "## Phone test builds" "$OUT/release-notes.md"'
rm -rf "$work/tagdist"; mv "$work/tagdist.keep" "$work/tagdist"
check "rc feed: a first feed is written to the branch, byte for byte, after the candidate's release" \
  'log_has "feed commit: Offer $rcv" && [[ $(line_of "feed commit:") -gt $(line_of "release create v$rcv ") ]] && cmp -s "$FS/feed" "$OUT/attest/latest.json"'
check "rc feed: no release but the candidate's own is created or changed (published releases can be immutable)" \
  '[[ $(grep -cE "^release (create|upload|edit) " "$LOG") -eq 1 ]]'
seed_rc_feed 0.1.0-rc.2
rc_run "$work/rcfeed"
check "rc feed: an older candidate on the branch is replaced" '[[ $status -eq 0 ]] && cmp -s "$FS/feed" "$OUT/attest/latest.json"'
for offered in 0.1.0-rc.10 0.1.0-rc.3 0.1.0 0.2.0-rc.1; do
  seed_rc_feed "$offered"
  rc_run "$work/rcfeed"
  check "rc feed: never moves the feed back from $offered to $rcv" \
    '[[ $status -eq 0 && "$(feed_version)" == "$offered" ]] && log_has "release create v$rcv " && ! log_has "feed commit:"'
done
seed_rc_feed 0.1.0-rc.2
FAKE_NO_FEED_BRANCH=1 rc_run "$work/rcfeed"
check "rc feed: a missing feed branch stops the publish before the candidate's release is created" \
  '[[ $status -ne 0 && "$(feed_version)" == 0.1.0-rc.2 ]] && grep -q "cannot read the branch update-feed" "$work/pub.out" && ! log_has "release create"'
seed_rc_feed 0.1.0-rc.2
FAKE_API_ERROR=feed rc_run "$work/rcfeed"
check "rc feed: a feed that cannot be read (503) is not taken for an absent one" \
  '[[ $status -ne 0 && "$(feed_version)" == 0.1.0-rc.2 ]] && ! log_has "feed commit:"'
seed_rc_feed 0.1.0-rc.2
FAKE_FEED_RACE=1 rc_run "$work/rcfeed"
check "rc feed: a feed that changed since it was read is refused, not overwritten" \
  '[[ $status -ne 0 && "$(feed_version)" == 0.1.0-rc.2 ]]'
# A re-run rebuilds and re-signs: the feed must take the published release's own latest.json, whose
# signatures match the files that release kept, never the re-run's.
seed_rc_feed 0.1.0-rc.2
jq '.notes = "first run"' "$work/rcfeed/latest.json" > "$FS/data/201"
FAKE_RC_PUBLISHED=1 FAKE_RELEASES=v$rcv FAKE_ASSET_COUNT=10 rc_run "$work/rcfeed"
check "rc feed: a rerun leaves the complete candidate release and moves the feed to that release's own latest.json" \
  '[[ $status -eq 0 && "$(jq -r .notes "$FS/feed")" == "first run" ]] && ! log_has "release create" && cmp -s "$FS/feed" "$OUT/published/latest.json"'
seed_rc_feed 0.1.0-rc.2
FAKE_RELEASES=v$rcv FAKE_ASSET_COUNT=10 rc_run "$work/rcfeed"
check "rc feed: a rerun over a candidate release without its own latest.json moves nothing" \
  '[[ $status -ne 0 && "$(feed_version)" == 0.1.0-rc.2 ]] && grep -q "no single latest.json" "$work/pub.out"'
seed_rc_feed 0.1.0-rc.2
jq '.platforms["linux-x86_64-appimage"].url = "https://example.invalid/x.AppImage"' "$work/rcfeed/latest.json" > "$FS/data/201"
FAKE_RC_PUBLISHED=1 FAKE_RELEASES=v$rcv FAKE_ASSET_COUNT=10 rc_run "$work/rcfeed"
check "rc feed: a rerun over a release whose latest.json points elsewhere moves nothing" \
  '[[ $status -ne 0 && "$(feed_version)" == 0.1.0-rc.2 ]] && grep -q "does not pin exact release URLs" "$work/pub.out"'
# what release-publish.sh refuses before any write
fs_reset
rm -rf "$work/rcfeed-x"; cp -R "$work/rcfeed" "$work/rcfeed-x"
printf 'tampered' >> "$work/rcfeed-x/dashpay-desktop-$rcv-macos-universal.app.tar.gz"
rc_run "$work/rcfeed-x"
check "rc feed: an app archive that is not the signed one is refused before any write" '[[ $status -ne 0 && $(writes) -eq 0 ]] && ! log_has "release create"'
rm -rf "$work/rcfeed-x"; cp -R "$work/rcfeed" "$work/rcfeed-x"; cp "$work/tagdist/dashpay-desktop-$rcv-linux-x86_64.AppImage" "$work/appimage.keep"
printf 'tampered' >> "$work/tagdist/dashpay-desktop-$rcv-linux-x86_64.AppImage"
fs_reset; rc_run "$work/rcfeed-x"
check "rc feed: an AppImage that is not the signed one is refused before any write" '[[ $status -ne 0 && $(writes) -eq 0 ]]'
cp "$work/appimage.keep" "$work/tagdist/dashpay-desktop-$rcv-linux-x86_64.AppImage"
cp "$work/rckeys/stranger.pub" "$rcroot/rust/crates/dw-app/dashpay-desktop-rc-updater.pub"
fs_reset; rc_run "$work/rcfeed"
check "rc feed: a feed not signed by the pinned candidate key is refused before any write" \
  '[[ $status -ne 0 && $(writes) -eq 0 ]] && grep -q "does not verify against the pinned candidate updater key" "$work/prep.out"'
cp "$work/rckeys/candidate.pub" "$rcroot/rust/crates/dw-app/dashpay-desktop-rc-updater.pub"
jq '.version = "0.1.0-rc.4"' "$work/rcfeed/latest.json" > "$work/rcfeed-x/latest.json"; cp "$work/rcfeed/dashpay-desktop-$rcv-macos-universal.app.tar.gz" "$work/rcfeed-x/"
fs_reset; rc_run "$work/rcfeed-x"
check "rc feed: a feed announcing another version is refused" '[[ $status -ne 0 && $(writes) -eq 0 ]]'
fs_reset; rc_run "$work/rcfeed" DW_SIGN_RC=1
check "rc feed: a candidate that waits for the release signer (DW_SIGN_RC=1) publishes no CI-signed feed" \
  '[[ $status -ne 0 && $(writes) -eq 0 ]] && grep -q "signed by the release signer publishes none" "$work/prep.out"'
fs_reset; status=0
VERSION=$ver GITHUB_EVENT_NAME=push GITHUB_REF=refs/heads/main GITHUB_SHA=$c2 FEED="$work/rcfeed" DIST="$dist" \
  "$rcroot/ci/github/release-publish.sh" prepare > "$work/prep.out" 2>&1 || status=$?
check "rc feed: main never publishes a candidate feed" '[[ $status -ne 0 && $(writes) -eq 0 ]]'

# --- Detached signing, fail-closed default (Decision 1), pinned manifest (H2/L4), keyless RC unchanged
write_manifest() { # write_manifest VERSION DIST FEED OUT_MANIFEST
  python3 - "$1" "$2" "$3" "$4" <<'PY'
import hashlib, json, sys
from pathlib import Path
v, d, f, m = sys.argv[1:]
names = [
    "SHA256SUMS", "SHA256SUMS.asc",
    f"dashpay-desktop-{v}-linux-amd64.deb",
    f"dashpay-desktop-{v}-linux-x86_64.AppImage",
    f"dashpay-desktop-{v}-linux-x86_64.flatpak",
    f"dashpay-desktop-{v}-macos-universal.dmg",
    f"dashpay-desktop-{v}-sbom-npm.cdx.json",
    f"dashpay-desktop-{v}-sbom-rust.cdx.json",
    f"dashpay-desktop-{v}-windows-x64-setup.exe",
]
if "-rc." not in v:  # a signed candidate has no macOS app archive and no stable manifest; no release has latest.json
    names += [f"dashpay-desktop-{v}-macos-universal.app.tar.gz", "stable-update.json", "stable-update.json.asc"]
files = {}
for n in sorted(names):
    p = Path(d) / n
    if not p.is_file():
        p = Path(f) / n
    files[n] = hashlib.sha256(p.read_bytes()).hexdigest()
Path(m).write_text(json.dumps({
    "schema": 1,
    "version": v,
    "pgp_fpr": "A" * 40,
    "apple_team_id": "TESTTEAM01",
    "windows_leaf_sha256": "sha256:" + "b" * 64,
    "files": files,
}, indent=2, sort_keys=True) + "\n")
PY
}

tag_bundles 0.1.0; printf -- '-----BEGIN PGP SIGNATURE-----\ntest\n-----END PGP SIGNATURE-----\n' > "$work/tagdist/SHA256SUMS.asc"; fs_reset
DIST=$work/tagdist DW_ALLOW_UNSIGNED_STABLE=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
check "tag v0.1.0 with SHA256SUMS.asc (DW_ALLOW_UNSIGNED_STABLE=1): attested and published (9 assets)" \
  '[[ $status -eq 0 && -f "$OUT/attest/SHA256SUMS.asc" ]] && log_has "release create v0.1.0 " && log_has "/SHA256SUMS.asc"'
DIST=$work/tagdist DW_ALLOW_UNSIGNED_STABLE=1 FAKE_RELEASES=v0.1.0 FAKE_ASSET_COUNT=9 run push refs/tags/v0.1.0 "$c2" 0.1.0
check "tag v0.1.0 with SHA256SUMS.asc, rerun: complete release (9 assets) is left as it is" \
  '[[ $status -eq 0 ]] && ! log_has "release create"'
stable_feed "$work/fout" 0.1.0
write_manifest 0.1.0 "$work/tagdist" "$work/fout" "$work/signed-manifest.json"
fs_reset
SIGNED_MANIFEST=$work/signed-manifest.json FEED=$work/fout DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0
check "stable tag (fail-closed default): with attached signatures (SHA256SUMS.asc, app archive, stable manifest pair, 12-file manifest) creates the release with all 12 attested assets as Latest" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 12 && -f "$OUT/attest/SHA256SUMS.asc" && ! -e "$OUT/attest/latest.json" ]] && log_has "/attest/SHA256SUMS.asc" && log_has "/attest/dashpay-desktop-0.1.0-macos-universal.app.tar.gz" && log_has "/attest/stable-update.json " && log_has "/attest/stable-update.json.asc" && ! log_has "release upload" && ! log_has "--latest=false"'
SIGNED_MANIFEST=$work/signed-manifest.json FEED=$work/fout DIST=$work/tagdist FAKE_RELEASES=v0.1.0 FAKE_ASSET_COUNT=12 FAKE_TAG_MANIFEST=$work/signed-manifest.json run push refs/tags/v0.1.0 "$c2" 0.1.0
check "Blocker #9: rerun of complete 12-asset signed release with matching remote digests is left as it is" \
  '[[ $status -eq 0 ]] && ! log_has "release create" && ! log_has "release upload" && grep -qF "all 12 published assets match" "$work/pub.out"'
fs_reset
SIGNED_MANIFEST=$work/signed-manifest.json FEED=$work/fout DIST=$work/tagdist FAKE_RELEASES=v0.1.0 FAKE_ASSET_COUNT=10 FAKE_TAG_MANIFEST=$work/signed-manifest.json run push refs/tags/v0.1.0 "$c2" 0.1.0
check "rerun over a signed release without the manifest pair (10 assets) is refused: nothing is added after publication" \
  '[[ $status -ne 0 && $(writes) -eq 0 ]] && grep -q "not complete" "$work/pub.out"'
fs_reset
SIGNED_MANIFEST=$work/signed-manifest.json FEED=$work/fout DIST=$work/tagdist FAKE_RELEASES=v0.1.0 FAKE_ASSET_COUNT=12 FAKE_TAG_MANIFEST=$work/signed-manifest.json FAKE_TAG_EXTRA="latest.json" run push refs/tags/v0.1.0 "$c2" 0.1.0
check "rerun of a signed release that carries latest.json fails closed" \
  '[[ $status -ne 0 && $(writes) -eq 0 ]] && grep -qF "unexpected asset '"'"'latest.json'"'"'" "$work/pub.out"'
fs_reset
SIGNED_MANIFEST=$work/signed-manifest.json FEED=$work/fout DIST=$work/tagdist FAKE_RELEASES=v0.1.0 FAKE_ASSET_COUNT=12 FAKE_TAG_MANIFEST=$work/signed-manifest.json FAKE_TAG_DIGEST_MISMATCH=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
check "Blocker #9: rerun of existing 12-asset signed release with differing remote asset digest fails closed" \
  '[[ $status -ne 0 && $(writes) -eq 0 ]] && grep -q "from signed-manifest.json" "$work/pub.out"'
# Blocker #1: real workflow_dispatch with DW_SIGNED_DISPATCH=1 publishes signed tag, refuses unsigned/RC/main
fs_reset
SIGNED_MANIFEST=$work/signed-manifest.json FEED=$work/fout DIST=$work/tagdist DW_SIGNED_DISPATCH=1 DW_SIGNING_REQUIRED=1 run workflow_dispatch refs/tags/v0.1.0 "$c2" 0.1.0
check "Blocker #1: workflow_dispatch with DW_SIGNED_DISPATCH=1 publishes all 12 attested signed assets" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 12 ]] && log_has "release create v0.1.0 " && log_has "/attest/SHA256SUMS.asc" && ! log_has "latest.json"'
fs_reset
SIGNED_MANIFEST=$work/signed-manifest.json FEED=$work/fout DIST=$work/tagdist run workflow_dispatch refs/tags/v0.1.0 "$c2" 0.1.0
check "Blocker #1: workflow_dispatch WITHOUT DW_SIGNED_DISPATCH=1 publishes nothing" '[[ $status -ne 0 && $(writes) -eq 0 ]]'
fs_reset
DIST=$work/tagdist DW_SIGNED_DISPATCH=1 DW_ALLOW_UNSIGNED_STABLE=1 run workflow_dispatch refs/tags/v0.1.0 "$c2" 0.1.0
refused "Blocker #1: DW_SIGNED_DISPATCH=1 refuses unsigned even if DW_ALLOW_UNSIGNED_STABLE=1"
fs_reset
DIST=$work/tagdist DW_SIGNED_DISPATCH=1 run workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "Blocker #1: DW_SIGNED_DISPATCH=1 never publishes an unsigned release candidate" '[[ $status -ne 0 && $(writes) -eq 0 ]]'
# H2: signed-manifest.json missing pgp_fpr is refused
jq 'del(.pgp_fpr)' "$work/signed-manifest.json" > "$work/signed-manifest-nofpr.json"
fs_reset
SIGNED_MANIFEST=$work/signed-manifest-nofpr.json FEED=$work/fout DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "H2: signed-manifest.json without pgp_fpr is refused"
# Missing signed-manifest.json (even with .asc and feed) is refused by default
fs_reset
SIGNED_MANIFEST=$work/no-such-manifest.json FEED=$work/fout DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "stable tag: final tag without signed-manifest.json fails closed by default"
check "stable tag: missing-manifest refusal names attached signatures, not CI secrets" \
  'grep -qF "signed-manifest.json" "$work/prep.out" && ! grep -qF "PRIVATE_KEY" "$work/prep.out"'
# L4: Tampering ANY of the 12 files (e.g., linux .deb, not just .exe) is refused
echo "tampered" >> "$work/tagdist/dashpay-desktop-0.1.0-linux-amd64.deb"
fs_reset
SIGNED_MANIFEST=$work/signed-manifest.json FEED=$work/fout DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "L4: final tag with tampered Linux .deb (12-file manifest mismatch) is refused"
# Decision 1: Unsigned final tag fails closed by default; DW_ALLOW_UNSIGNED_STABLE=1 allows it; DW_SIGNING_REQUIRED=1 overrides escape hatch
rm -f "$work/signed-manifest.json"
tag_bundles 0.1.0; fs_reset
DIST=$work/tagdist run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "Decision 1: unsigned final tag fails closed by default (no env vars set)"
check "Decision 1: unsigned final tag refusal names SHA256SUMS.asc, the macOS app archive, and signed-manifest.json" \
  'grep -qF "SHA256SUMS.asc" "$work/prep.out" && grep -qF "macOS app archive" "$work/prep.out" && grep -qF "signed-manifest.json" "$work/prep.out" && ! grep -qF "PRIVATE_KEY" "$work/prep.out"'
fs_reset
DIST=$work/tagdist DW_ALLOW_UNSIGNED_STABLE=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
check "Decision 1: unsigned final tag succeeds only with explicit DW_ALLOW_UNSIGNED_STABLE=1" \
  '[[ $status -eq 0 && ! -f "$OUT/attest/SHA256SUMS.asc" ]] && ! log_has "SHA256SUMS.asc"'
fs_reset
DIST=$work/tagdist DW_ALLOW_UNSIGNED_STABLE=1 DW_SIGNING_REQUIRED=1 run push refs/tags/v0.1.0 "$c2" 0.1.0
refused "Decision 1: DW_SIGNING_REQUIRED=1 overrides DW_ALLOW_UNSIGNED_STABLE=1"
# Keyless RC stays unchanged even when DW_SIGNING_REQUIRED=1 (8 assets, no .asc, nothing required)
tag_bundles 0.1.0-rc.1; fs_reset
DIST=$work/tagdist DW_SIGNING_REQUIRED=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "keyless release candidate publishes 8 assets unchanged (no .asc, no feed, no override needed)" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 8 ]] && log_has "release create v0.1.0-rc.1 " && log_has "--prerelease" && ! log_has "SHA256SUMS.asc" && ! log_has "latest.json"'
# Signed release candidate (DW_SIGN_RC=1, docs/release/RC-SIGNING.md): published only by the signed dispatch,
# with SHA256SUMS.asc and a 9-file manifest (no updater feed), as a prerelease
fs_reset
DIST=$work/tagdist DW_SIGN_RC=1 run push refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "signed RC: with DW_SIGN_RC=1 a pushed candidate never publishes keyless (release.yml waits for signatures)"
check "signed RC: the refusal names SHA256SUMS.asc, the manifest and RC-SIGNING.md, not an app archive" \
  'grep -qF "SHA256SUMS.asc" "$work/prep.out" && grep -qF "signed-manifest.json" "$work/prep.out" && grep -qF "RC-SIGNING.md" "$work/prep.out" && ! grep -qF "app archive" "$work/prep.out"'
printf -- '-----BEGIN PGP SIGNATURE-----\nrc\n-----END PGP SIGNATURE-----\n' > "$work/tagdist/SHA256SUMS.asc"
write_manifest 0.1.0-rc.1 "$work/tagdist" "$work/no-feed" "$work/rc-manifest.json"
fs_reset
SIGNED_MANIFEST=$work/rc-manifest.json DIST=$work/tagdist DW_SIGNED_DISPATCH=1 DW_SIGNING_REQUIRED=1 run workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "signed RC: the signed dispatch publishes 9 attested assets as a prerelease, with SHA256SUMS.asc and no feed" \
  '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 9 ]] && log_has "release create v0.1.0-rc.1 " && log_has "--prerelease" && log_has "--latest=false" && log_has "/attest/SHA256SUMS.asc" && ! log_has "latest.json" && ! log_has "app.tar.gz"'
SIGNED_MANIFEST=$work/rc-manifest.json DIST=$work/tagdist DW_SIGNED_DISPATCH=1 DW_SIGNING_REQUIRED=1 FAKE_RELEASES=v0.1.0-rc.1 FAKE_ASSET_COUNT=9 FAKE_TAG_MANIFEST=$work/rc-manifest.json run workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "signed RC: a rerun over the complete 9-asset release with matching digests leaves it as it is" \
  '[[ $status -eq 0 ]] && ! log_has "release create" && grep -qF "all 9 published assets match" "$work/pub.out"'
fs_reset
SIGNED_MANIFEST=$work/rc-manifest.json DIST=$work/tagdist DW_SIGNED_DISPATCH=1 FAKE_RELEASES=v0.1.0-rc.1 FAKE_ASSET_COUNT=9 FAKE_TAG_MANIFEST=$work/rc-manifest.json FAKE_TAG_DIGEST_MISMATCH=1 run workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
check "signed RC: a rerun over a release whose asset digest differs fails closed" '[[ $status -ne 0 && $(writes) -eq 0 ]]'
jq '.files["latest.json"] = ("c" * 64)' "$work/rc-manifest.json" > "$work/rc-manifest-10.json"
fs_reset
SIGNED_MANIFEST=$work/rc-manifest-10.json DIST=$work/tagdist DW_SIGNED_DISPATCH=1 run workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "signed RC: a manifest with other than 9 files (here an updater feed entry) is refused"
rm -rf "$work/rc-feed"; mkdir -p "$work/rc-feed"
echo '{}' > "$work/rc-feed/latest.json"; echo app > "$work/rc-feed/dashpay-desktop-0.1.0-rc.1-macos-universal.app.tar.gz"
fs_reset
SIGNED_MANIFEST=$work/rc-manifest.json FEED=$work/rc-feed DIST=$work/tagdist DW_SIGNED_DISPATCH=1 run workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "signed RC: an updater feed on a candidate is refused, even on the signed dispatch"
rm -f "$work/tagdist/SHA256SUMS.asc"; fs_reset
SIGNED_MANIFEST=$work/rc-manifest.json DIST=$work/tagdist DW_SIGNED_DISPATCH=1 run workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "signed RC: the signed dispatch without SHA256SUMS.asc is refused"
echo "tampered" >> "$work/tagdist/dashpay-desktop-0.1.0-rc.1-windows-x64-setup.exe"
printf -- '-----BEGIN PGP SIGNATURE-----\nrc\n-----END PGP SIGNATURE-----\n' > "$work/tagdist/SHA256SUMS.asc"; fs_reset
SIGNED_MANIFEST=$work/rc-manifest.json DIST=$work/tagdist DW_SIGNED_DISPATCH=1 run workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
refused "signed RC: an installer that differs from the manifest is refused"
rm -rf "$work/maindist"; cp -R "$dist" "$work/maindist"
printf -- '-----BEGIN PGP SIGNATURE-----\nmain\n-----END PGP SIGNATURE-----\n' > "$work/maindist/SHA256SUMS.asc"; fs_reset; unset FAKE_CONT_RELEASE
DIST=$work/maindist run push refs/heads/main "$c2" "$ver"
refused "main never publishes SHA256SUMS.asc"

# --- tauri-build.sh: DW_ENABLE_UPDATER=1 embeds the stable manifest URL with zero private keys and refuses any minisign
# key (the stable track trusts only the pinned OpenPGP key, docs/release/STABLE-UPDATES.md)
python3 - "$work" "$here" <<'PY'
import base64, importlib.util, json, sys
from pathlib import Path
wk, here = Path(sys.argv[1]), Path(sys.argv[2])
vm_spec = importlib.util.spec_from_file_location("vm_tb", str(here / "verify-minisign.py"))
vm = importlib.util.module_from_spec(vm_spec); vm_spec.loader.exec_module(vm)

def enc(pt):
    x, y, z, _ = pt
    zi = pow(z, vm._P - 2, vm._P)
    return (((y * zi) % vm._P) | ((((x * zi) % vm._P) & 1) << 255)).to_bytes(32, "little")

# Find an order-8 torsion point T8 and compute torsion-shifted retired key A' = A_retired + T8 (L2)
ident = (1).to_bytes(32, "little")
t8 = None
for y in range(2, 10000):
    pt = vm._ed_decode_point(y.to_bytes(32, "little"))
    if pt is None:
        continue
    q = vm._ed_scalar_mul(pt, vm._L)
    if enc(q) != ident and enc(vm._ed_scalar_mul(q, 4)) != ident:
        t8 = q
        break
assert t8 is not None

valid_ed25519 = bytes.fromhex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
retired_ed25519 = bytes.fromhex("5482c426fb97af310e6cccdb492b20e0fa2fa94dc9bc0424066ecd7e1a144152")
torsion_retired_ed25519 = enc(vm._ed_point_add(vm._ed_decode_point(retired_ed25519), t8))

def make_conf(kid_hex: str, path: Path, ed_bytes: bytes = valid_ed25519) -> None:
    kid = bytes.fromhex(kid_hex)[::-1]
    pub = b"Ed" + kid + ed_bytes
    b64 = base64.b64encode(f"untrusted comment: minisign public key: {kid_hex}\n{base64.b64encode(pub).decode()}\n".encode()).decode()
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps({"plugins": {"updater": {"pubkey": b64}}}))

make_conf("1122334455667788", wk / "tb-ok/tauri.conf.json")
make_conf("ED322B963B527B21", wk / "tb-retired/tauri.conf.json")
make_conf("1122334455667788", wk / "tb-relabelled/tauri.conf.json", retired_ed25519)
make_conf("1122334455667788", wk / "tb-torsion/tauri.conf.json", torsion_retired_ed25519)
make_conf("1122334455667788", wk / "tb-ident/tauri.conf.json", ident)
for d in ("tb-empty", "tb-overlay", "tb-file"):
    (wk / d).mkdir(parents=True, exist_ok=True)
(wk / "tb-empty/tauri.conf.json").write_text(json.dumps({"plugins": {"updater": {"pubkey": "", "endpoints": []}}}))
(wk / "tb-nokey").mkdir(parents=True, exist_ok=True)
(wk / "tb-nokey/tauri.conf.json").write_text(json.dumps({"plugins": {"updater": {"endpoints": []}}}))
# L1: an empty base tauri.conf.json with a sibling tauri.macos.conf.json that sets a pubkey
(wk / "tb-overlay/tauri.conf.json").write_text((wk / "tb-empty/tauri.conf.json").read_text())
make_conf("ED322B963B527B21", wk / "tb-overlay/tauri.macos.conf.json")
make_conf("1122334455667788", wk / "tb-file/extra.json")
PY
tb() { # tb ENABLE_UPDATER LOCAL_KEY [TAURI_CONF] [EXTRA_ARGS...]: runs tauri-build.sh with fake pnpm; sets $tbs, $TB
  local env_file=$work/tb-env en=$1 lk=$2 tc=${3:-$work/tb-ok/tauri.conf.json}
  shift 3 2>/dev/null || shift $#
  : > "$env_file"
  tbs=0
  TB=$(cd "$work" && PATH="$work/tb-bin:$PATH" DW_ENABLE_UPDATER=$en TAURI_SIGNING_PRIVATE_KEY=$lk \
    TAURI_CONF=$tc GITHUB_ENV=$env_file "$here/tauri-build.sh" --bundles appimage "$@" 2>&1) || tbs=$?
}
mkdir -p "$work/tb-bin"
printf '#!/usr/bin/env bash\necho "pnpm $*"\n' > "$work/tb-bin/pnpm"; chmod +x "$work/tb-bin/pnpm"
tb 1 "" "$work/tb-empty/tauri.conf.json"
check "tauri-build: DW_ENABLE_UPDATER=1 with an empty pubkey merges the manifest URL with createUpdaterArtifacts=false and no secret" \
  '[[ $tbs -eq 0 && "$TB" == *"--config ../../rust/crates/dw-app/tauri.updater.conf.json"* && "$TB" == *"createUpdaterArtifacts\":false"* && ! -s "$work/tb-env" ]]'
tb 1 "" "$work/tb-nokey/tauri.conf.json"
check "tauri-build: DW_ENABLE_UPDATER=1 with no pubkey field builds too" '[[ $tbs -eq 0 && "$TB" == *"tauri.updater.conf.json"* ]]'
for d in tb-ok tb-retired tb-relabelled tb-torsion tb-ident; do
  tb 1 "" "$work/$d/tauri.conf.json"
  check "tauri-build: DW_ENABLE_UPDATER=1 refuses any minisign key in tauri.conf.json ($d)" \
    '[[ $tbs -ne 0 && "$TB" == *"refusing plugins.updater.pubkey in"* && "$TB" != *"pnpm tauri build"* ]]'
done
tb 1 "" "$work/tb-overlay/tauri.conf.json"
check "L1: tauri-build refuses plugins.updater.pubkey in sibling tauri.macos.conf.json" \
  '[[ $tbs -ne 0 && "$TB" == *"tauri.macos.conf.json"* && "$TB" != *"pnpm tauri build"* ]]'
tb 1 "" "$work/tb-empty/tauri.conf.json" --config '{"plugins":{"updater":{"pubkey":"evil"}}}'
check "L1: tauri-build refuses plugins.updater.pubkey in inline --config JSON" \
  '[[ $tbs -ne 0 && "$TB" == *"inline --config JSON"* && "$TB" != *"pnpm tauri build"* ]]'
tb 1 "" "$work/tb-empty/tauri.conf.json" --config="$work/tb-file/extra.json"
check "L1: tauri-build refuses plugins.updater.pubkey in a --config= file" \
  '[[ $tbs -ne 0 && "$TB" == *"tb-file/extra.json"* && "$TB" != *"pnpm tauri build"* ]]'
tb 1 "" "$work/tb-empty/tauri.conf.json" --config "$work/no-such-config.json"
check "tauri-build: a --config file it cannot read is refused" '[[ $tbs -ne 0 && "$TB" == *"cannot read"* ]]'
tbs=0; TB=$(cd "$work" && PATH="$work/tb-bin:$PATH" DW_ENABLE_UPDATER=1 TAURI_CONF=$work/tb-empty/tauri.conf.json \
  TAURI_CONFIG='{"plugins":{"updater":{"pubkey":"evil"}}}' "$here/tauri-build.sh" --bundles appimage 2>&1) || tbs=$?
check "L1: tauri-build refuses plugins.updater.pubkey in TAURI_CONFIG" '[[ $tbs -ne 0 && "$TB" != *"pnpm tauri build"* ]]'
tb 0 "" "$work/tb-retired/tauri.conf.json"
check "tauri-build: plain build without DW_ENABLE_UPDATER adds no updater config" \
  '[[ $tbs -eq 0 && "$TB" == *"pnpm tauri build --bundles appimage"* && "$TB" != *config* && ! -s "$work/tb-env" ]]'
tb 0 local-key
check "tauri-build: TAURI_SIGNING_PRIVATE_KEY is refused (no build makes minisign updater artifacts)" \
  '[[ $tbs -ne 0 && "$TB" == *"TAURI_SIGNING_PRIVATE_KEY"* && "$TB" != *"pnpm tauri build"* ]]'
# DW_RC_UPDATER=1: the candidate overlay (both feed URLs), no key, the pinned candidate key checked against the stable one.
tbrc() { # tbrc RC ENABLE_UPDATER TAURI_CONF: runs tauri-build.sh with DW_RC_UPDATER; sets $tbs, $TB
  : > "$work/tb-env"
  tbs=0
  TB=$(cd "$work" && PATH="$work/tb-bin:$PATH" DW_RC_UPDATER=$1 DW_ENABLE_UPDATER=$2 TAURI_SIGNING_PRIVATE_KEY= \
    TAURI_CONF=$3 GITHUB_ENV=$work/tb-env "$here/tauri-build.sh" --bundles appimage 2>&1) || tbs=$?
}
for d in tb-rc tb-rc-empty tb-rc-same tb-rc-retired; do mkdir -p "$work/$d"; done
cp "$here/../../rust/crates/dw-app/tauri.conf.json" "$here/../../rust/crates/dw-app/dashpay-desktop-rc-updater.pub" "$work/tb-rc/"
cp "$work/tb-empty/tauri.conf.json" "$here/../../rust/crates/dw-app/dashpay-desktop-rc-updater.pub" "$work/tb-rc-empty/"
cp "$work/tb-ok/tauri.conf.json" "$work/tb-rc-same/"
jq -r .plugins.updater.pubkey "$work/tb-ok/tauri.conf.json" > "$work/tb-rc-same/dashpay-desktop-rc-updater.pub"
cp "$work/tb-ok/tauri.conf.json" "$work/tb-rc-retired/"
jq -r .plugins.updater.pubkey "$work/tb-retired/tauri.conf.json" > "$work/tb-rc-retired/dashpay-desktop-rc-updater.pub"
tbrc 1 0 "$work/tb-rc/tauri.conf.json"
check "tauri-build: DW_RC_UPDATER=1 merges the candidate overlay alone with createUpdaterArtifacts=false, no secret" \
  '[[ $tbs -eq 0 && "$TB" == *"--config ../../rust/crates/dw-app/tauri.candidate.conf.json"* && "$TB" == *"createUpdaterArtifacts\":false"* && "$TB" != *"tauri.updater.conf.json"* && "$TB" == *"204CD5E2247145F9"* && ! -s "$work/tb-env" ]]'
tbrc 1 0 "$work/tb-rc-empty/tauri.conf.json"
check "tauri-build: DW_RC_UPDATER=1 builds when tauri.conf.json has no minisign key (the stable track has none)" \
  '[[ $tbs -eq 0 && "$TB" == *"tauri.candidate.conf.json"* && "$TB" == *"204CD5E2247145F9"* ]]'
tbrc 1 1 "$work/tb-rc/tauri.conf.json"
check "tauri-build: DW_RC_UPDATER=1 with DW_ENABLE_UPDATER=1 is refused (a candidate or a stable release)" '[[ $tbs -ne 0 && "$TB" != *"pnpm tauri build"* ]]'
tbrc 1 0 "$work/tb-rc-same/tauri.conf.json"
check "tauri-build: DW_RC_UPDATER=1 refuses a candidate key that is the stable key" \
  '[[ $tbs -ne 0 && "$TB" == *"the candidate feed needs a key of its own"* && "$TB" != *"pnpm tauri build"* ]]'
tbrc 1 0 "$work/tb-rc-retired/tauri.conf.json"
check "tauri-build: DW_RC_UPDATER=1 refuses a retired key as the candidate key" '[[ $tbs -ne 0 && "$TB" == *"ED322B963B527B21"* ]]'
tbrc 0 0 "$work/tb-rc/tauri.conf.json"
check "tauri-build: DW_RC_UPDATER=0 is the plain build" '[[ $tbs -eq 0 && "$TB" == *"pnpm tauri build --bundles appimage"* && "$TB" != *config* ]]'
# A leading `bundle` packages what `tauri build --no-bundle` compiled, with the same config merges and refusals.
tbb() { # tbb RC ENABLE_UPDATER TAURI_CONF [EXTRA_ARGS...]: runs `tauri-build.sh bundle`; sets $tbs, $TB
  local rc=$1 en=$2 tc=$3
  shift 3
  tbs=0
  TB=$(cd "$work" && PATH="$work/tb-bin:$PATH" DW_RC_UPDATER=$rc DW_ENABLE_UPDATER=$en TAURI_SIGNING_PRIVATE_KEY= \
    TAURI_CONF=$tc GITHUB_ENV=$work/tb-env "$here/tauri-build.sh" bundle --target universal-apple-darwin --bundles dmg "$@" 2>&1) || tbs=$?
}
tbb 0 0 "$work/tb-rc/tauri.conf.json"
check "tauri-build bundle: the plain bundle runs tauri bundle, not tauri build" \
  '[[ $tbs -eq 0 && "$TB" == *"pnpm tauri bundle --target universal-apple-darwin --bundles dmg"* && "$TB" != *"tauri build"* && "$TB" != *config* ]]'
tbb 1 0 "$work/tb-rc/tauri.conf.json"
check "tauri-build bundle: DW_RC_UPDATER=1 bundles with the candidate feed config the build compiled in" \
  '[[ $tbs -eq 0 && "$TB" == *"pnpm tauri bundle --target universal-apple-darwin"* && "$TB" == *"--config ../../rust/crates/dw-app/tauri.candidate.conf.json"* && "$TB" == *"createUpdaterArtifacts\":false"* ]]'
tbb 0 1 "$work/tb-empty/tauri.conf.json"
check "tauri-build bundle: DW_ENABLE_UPDATER=1 bundles with the stable manifest config" \
  '[[ $tbs -eq 0 && "$TB" == *"pnpm tauri bundle --target universal-apple-darwin"* && "$TB" == *"tauri.updater.conf.json"* ]]'
tbb 0 1 "$work/tb-empty/tauri.conf.json" --config '{"plugins":{"updater":{"pubkey":"evil"}}}'
check "tauri-build bundle: DW_ENABLE_UPDATER=1 refuses a minisign key in --config" \
  '[[ $tbs -ne 0 && "$TB" == *"inline --config JSON"* && "$TB" != *"pnpm tauri"* ]]'
python3 -I - "$here/../../rust/crates/dw-app" <<'PY' > "$work/rc-conf.out" 2>&1 && rc_conf=0 || rc_conf=$?
import json, sys
from pathlib import Path
d = Path(sys.argv[1])
cand = json.loads((d / "tauri.candidate.conf.json").read_text())
feeds = [
    "https://github.com/dashpay/dashpay-desktop/releases/latest/download/stable-update.json",
    "https://raw.githubusercontent.com/dashpay/dashpay-desktop/update-feed/candidate/latest.json"]
assert cand == {"plugins": {"updater": {"endpoints": feeds}}}, cand
src = (d / "src/updates.rs").read_text()
for url in feeds:
    assert f'"{url}"' in src, url
PY
check "the candidate overlay carries only the two pinned feed URLs of updates.rs" '[[ $rc_conf -eq 0 ]]'
if [[ $rc_conf -ne 0 ]]; then cat "$work/rc-conf.out" >&2; fi
export GITHUB_SHA=$c2

# --- changes_since: a candidate's page lists what merged since the tag before it
ch=$work/changes
git init -q "$ch"
ch_git() { git -C "$ch" -c user.name=t -c user.email=t@example.com "$@"; }
ch_commit() { ch_git commit -q --allow-empty -m "$1"; }
# The dates set the order of the tags.
ch_tag() { GIT_COMMITTER_DATE="2026-01-0$2T00:00:00Z" ch_git tag -a "$1" -m x; }
changes() { # changes <tag>: runs the function by itself, as publish does
  (cd "$ch" && tag=$1 sha=$(git rev-parse "$1^{commit}") repo=o/r &&
    eval "$(sed -n '/^changes_since() {/,/^}/p' "$here/release-publish.sh")" && changes_since) > "$work/changes.out"
}
ch_commit one; ch_tag v1.0.0 1
ch_commit "merge: fix(send): a (#2)"; ch_commit "merge: docs: b (#3)"; ch_tag v1.0.1-rc.1 2
ch_commit "merge: feat(pay): c (#4)"; ch_commit "merge: test(pay): d (#5)"; ch_tag v0.0.0-rel1 3; ch_commit "fix: e (#6)"; ch_tag v1.0.1-rc.2 4
ch_tag v1.0.1-rc.3 5
printf '<details>\n<summary><strong>Changes since v1.0.0</strong></summary>\n\n- fix(send): a (#2)\n- and 1 more\n\n[Every commit](https://github.com/o/r/compare/v1.0.0...v1.0.1-rc.1)\n\n</details>\n' > "$work/changes-rc1"
check "changes: the first candidate of a version lists what merged since the last stable release" \
  'changes v1.0.1-rc.1 && cmp "$work/changes.out" "$work/changes-rc1"'
printf '<details>\n<summary><strong>Changes since v1.0.1-rc.1</strong></summary>\n\n- feat(pay): c (#4)\n- fix: e (#6)\n- and 1 more\n\n[Every commit](https://github.com/o/r/compare/v1.0.1-rc.1...v1.0.1-rc.2)\n\n</details>\n' > "$work/changes-rc2"
check "changes: the next one lists features, then fixes, since the candidate before it, whatever other tags lie between" \
  'changes v1.0.1-rc.2 && cmp "$work/changes.out" "$work/changes-rc2"'
check "changes: a second tag on one commit lists the same" \
  'changes v1.0.1-rc.3 && sed "s/rc\.3)/rc.2)/" "$work/changes.out" | cmp - "$work/changes-rc2"'
check "changes: nothing without an earlier tag" 'changes v1.0.0 && [[ ! -s "$work/changes.out" ]]'
for i in $(seq 160); do ch_commit "fix: number $i"; done; ch_tag v1.0.1-rc.4 6
check "changes: 150 lines at most, and the rest counted" \
  'changes v1.0.1-rc.4 && [[ $(grep -c "^- fix" "$work/changes.out") -eq 150 ]] && grep -qxF -- "- and 10 more" "$work/changes.out"'
ch_commit 'fix(x)!: [a](https://b) ![c](d) <s> `e` @f &#64;h \g *i* _j_ ~~k~~ $l$ (#7)'; ch_commit $'fix(y): cr\r~~~\r# h (#8)'; ch_tag v1.0.1-rc.5 7
cat > "$work/changes-odd" <<'ODD'
- fix(x)\!: \[a\](https://b) \!\[c\](d) \<s\> \`e\` @&#8203;f &amp;#64;h \\g \*i\* \_j\_ \~\~k\~\~ &#8203;$&#8203;l&#8203;$&#8203; (#7)
- fix(y): cr \~\~\~ # h (#8)
ODD
check "changes: a title makes no link, image, tag, code, emphasis, math, mention or second line" \
  'changes v1.0.1-rc.5 && grep "^- " "$work/changes.out" | cmp - "$work/changes-odd"'
page() ( # page <limit>: a candidate's page of a list, notes and a phone section
  tag=v1.0.1-rc.2 under_test=0 body_limit=$1
  changes_since() { printf 'list\n'; }
  release_text() { printf 'notes\n\nphone\n'; }
  eval "$(sed -n '/^tag_body() {/,/^}/p' "$here/release-publish.sh")"
  tag_body
)
check "changes: above the notes when the page has room, to the last character" '[[ "$(page 19)" == list$'"'\\n\\n'"'notes$'"'\\n\\n'"'phone ]]'
check "changes: left out when the page would be too long" '[[ "$(page 18)" == notes$'"'\\n\\n'"'phone ]]'

# --- stable_notes: one notes file, a candidate's wording and a stable release's
sn() { # sn FILE: stable_notes from release-publish.sh, alone; output in $work/sn.out, sets $sn_rc
  sn_rc=0
  bash -c "$(sed -n '/^stable_notes() {$/,/^}$/p' "$here/release-publish.sh"); stable_notes \"\$1\"" _ "$1" > "$work/sn.out" 2> "$work/sn.err" || sn_rc=$?
}
printf '%s\n' 'both' '<!-- candidate -->' 'rc only <!-- why -->' '<!-- /candidate -->' '<!-- stable' 'stable only' '/stable -->' 'end' > "$work/sn.md"
sn "$work/sn.md"
check "stable notes: candidate blocks go, stable blocks show, the rest stays" \
  '[[ $sn_rc -eq 0 && "$(cat "$work/sn.out")" == "both"$'"'\\n'"'"stable only"$'"'\\n'"'"end" ]]'
for broken in '<!-- candidate -->' '<!-- stable' '<!-- /candidate -->' '/stable -->' $'<!-- candidate -->\n<!-- stable\n/stable -->\n<!-- /candidate -->'; do
  printf 'a\n%s\nb\n' "$broken" > "$work/sn.md"
  sn "$work/sn.md"
  check "stable notes: refuses unbalanced or nested markers (${broken%%$'\n'*})" '[[ $sn_rc -ne 0 && -s "$work/sn.err" ]]'
done
for notes_file in "$here/../../docs/release/"[0-9]*-notes.md; do
  sn "$notes_file"
  check "stable notes: ${notes_file##*/} renders for a stable release, with no marker left" \
    '[[ $sn_rc -eq 0 && -s "$work/sn.out" ]] && ! grep -qE "^(<!-- /?candidate -->|<!-- stable|/stable -->)$" "$work/sn.out"'
done
# --- the layout of a release page (CHECKLIST.md §3): GitHub shows every line break of a body, and Markdown in a <details>
# section only between blank lines. The notes up to 1.0.0 are older than this rule.
layout() { # layout FILE: prints each line of a release body that breaks the rule, fails when there is one
  python3 -I - "$1" <<'PY'
import re, sys

text = re.sub(r"<!--.*?-->", lambda m: "\n" * m.group().count("\n"), open(sys.argv[1], encoding="utf-8").read(), flags=re.S)
lines = text.split("\n") + [""]
own_line = re.compile(r"\s*([-*+] |\d+[.)] |#{1,6} |\||<|```|~~~)")
source = open(sys.argv[1], encoding="utf-8").read().split("\n") + [""]
bad, fence, before = [], False, ""
for n, line in enumerate(lines[:-1], 1):
    if line.lstrip("> \t").startswith(("```", "~~~")):
        fence, before = not fence, ""
        continue
    if fence:
        continue
    if "</summary>" in line and source[n].strip():
        bad.append(f"line {n}: no blank line after </summary>")
    if line.strip() == "</details>" and lines[n - 2].strip():
        bad.append(f"line {n}: no blank line before </details>")
    prose = re.sub(r"^\s*>\s?", "", line)
    if prose.strip() and before and not own_line.match(prose):
        bad.append(f"line {n}: continues the line above: {prose.strip()[:60]}")
    before = "" if re.match(r"\s*(#{1,6} |\||<|\[!)", prose) else prose.strip()
print("\n".join(bad))
sys.exit(bool(bad))
PY
}
for notes_file in "$here/../../docs/release/"[0-9]*-notes.md; do
  case "${notes_file##*/}" in 0.*-notes.md | 1.0.0-notes.md) continue ;; esac
  sn "$notes_file"
  check "layout: ${notes_file##*/} has no wrapped text and blank lines inside each <details>, for a candidate and a stable release" \
    'layout "$notes_file" >&2 && layout "$work/sn.out" >&2'
done
check "layout: the generated list of a candidate's changes keeps to it" 'layout "$work/changes-rc2" >&2 && layout "$work/changes.out" >&2'
printf '%s\n' '1) one' '2) two' '' '~~~' 'a' 'b' '~~~' '' '> ```' '> a' '> b' '> ```' '' $'\t```' $'\ta' $'\tb' $'\t```' > "$work/fences.md"
check "layout: takes numbered lists and fenced code, also quoted or indented" 'layout "$work/fences.md" >&2'
printf '%s\n' '- one' '  two' > "$work/wrapped.md"
printf '%s\n' '> [!NOTE]' '> one' '> two' > "$work/quoted.md"
printf '%s\n' '<details>' '<summary>a</summary>' '- one' '' '</details>' > "$work/tight.md"
printf '%s\n' '<details>' '<summary>a</summary>' '' '- one' '</details>' > "$work/tight-end.md"
printf '%s\n' '<details>' '<summary>a</summary>' '<!-- candidate -->' '- one' '' '</details>' > "$work/tight-marker.md"
for broken in wrapped quoted tight tight-end tight-marker; do
  check "layout: refuses a $broken body" '! layout "$work/$broken.md" > /dev/null'
done
sn "$here/../../docs/release/1.0.0-notes.md"
check "stable notes: 1.0.0 says that its installer and checksums are signed, and nothing about unsigned ones or phone builds" \
  'grep -q "It is signed by Dash Core Group" "$work/sn.out" && grep -q "SHA256SUMS.asc. is signed with the stable release key" "$work/sn.out" && ! sed "/^<!--\$/,/^-->\$/d" "$work/sn.out" | grep -qE "installer is unsigned|not code-signed|isn.t signed|Android test builds"'
check "stable notes: the fingerprint in the 1.0.0 notes is the pinned release key's" \
  'grep -oE "ECD4 [0-9A-F ]+" "$work/sn.out" | head -1 | tr -d " " | grep -qx "$(jq -r .pgp_fingerprint "$here/../../docs/release/signing-identities.json")"'

# --- classify and decide
check "classify: main push" '[[ $(GITHUB_EVENT_NAME=push GITHUB_REF=refs/heads/main "$here/release-publish.sh" classify) == main ]]'
check "classify: release tag" '[[ $(GITHUB_EVENT_NAME=push GITHUB_REF=refs/tags/v0.1.0-rc.2 "$here/release-publish.sh" classify) == tag ]]'
check "classify: signed workflow_dispatch on stable tag" '[[ $(GITHUB_EVENT_NAME=workflow_dispatch GITHUB_REF=refs/tags/v0.1.0 DW_SIGNED_DISPATCH=1 "$here/release-publish.sh" classify) == tag ]]'
check "classify: signed workflow_dispatch on a candidate tag; a dry-run tag stays skip" \
  '[[ $(GITHUB_EVENT_NAME=workflow_dispatch GITHUB_REF=refs/tags/v0.1.0-rc.1 DW_SIGNED_DISPATCH=1 "$here/release-publish.sh" classify) == tag && $(GITHUB_EVENT_NAME=workflow_dispatch GITHUB_REF=refs/tags/v0.0.0-rel8 DW_SIGNED_DISPATCH=1 "$here/release-publish.sh" classify) == skip ]]'
check "classify: dry-run tag, branch, PR, dispatch" '[[ $({ for r in refs/tags/v0.0.0-rel8 refs/heads/dw/x; do GITHUB_EVENT_NAME=push GITHUB_REF=$r "$here/release-publish.sh" classify; done; for e in pull_request workflow_dispatch; do GITHUB_EVENT_NAME=$e GITHUB_REF=refs/heads/main "$here/release-publish.sh" classify; done; } | tr "\n" " ") == "skip skip skip skip " ]]'
# decide <event> <ref> <sha> <base> [repo]: prints "publish build"
decide() {
  local out=$work/decide.out
  : > "$out"
  GITHUB_EVENT_NAME=$1 GITHUB_REF=$2 GITHUB_SHA=$3 DECIDE_BASE=${4:-} GITHUB_REPOSITORY=${5:-dashpay/dashpay-desktop} \
    GITHUB_OUTPUT=$out DECIDE_NO_FETCH=1 "$here/release-decide.sh" > "$work/decide.log" 2>&1 || { echo "decide-failed"; return; }
  echo "$(sed -n 's/^publish=//p' "$out") $(sed -n 's/^build=//p' "$out")"
}
check "decide: push to main publishes and builds" '[[ $(decide push refs/heads/main "$c2" "$c1") == "true true" ]]'
check "decide: a docs-only change to main still builds" '[[ $(decide push refs/heads/main "$newer" "$c2") == "false true" ]]'
check "decide: a release tag on main publishes" '[[ $(decide push refs/tags/v0.1.0 "$c2" 0000000000000000000000000000000000000000) == "true true" ]]'
check "decide: a release tag OFF main does not publish (so the write job never starts)" '[[ $(decide push refs/tags/v0.1.0 "$side" "") == "false true" ]]'
check "decide: an rc tag off main does not publish" '[[ $(decide push refs/tags/v0.1.0-rc.1 "$code" "") == "false true" ]]'
check "decide: a dry-run tag does not publish" '[[ $(decide push refs/tags/v0.0.0-rel8 "$c2" "") == "false true" ]]'
check "decide: main on a commit outside origin/main does not publish" '[[ $(decide push refs/heads/main "$side" "") == "false true" ]]'
check "decide: another repository does not publish" '[[ $(decide push refs/heads/main "$c2" "" someone/dashwallet-desktop) == "false true" ]]'
check "decide: the moved repository does not publish under its old names" \
  '[[ $(decide push refs/heads/main "$c2" "" PastaPastaPasta/dashpay-desktop) == "false true" && $(decide push refs/heads/main "$c2" "" PastaPastaPasta/dashwallet-desktop) == "false true" ]]'
check "decide: a pull request and a dispatch do not publish" '[[ $(decide pull_request refs/pull/9/merge "$c2" "$c1") == "false true" && $(decide workflow_dispatch refs/heads/main "$c2" "") == "false true" ]]'
check "decide: the schedule builds main and does not publish" '[[ $(decide schedule refs/heads/main "$c2" "") == "false true" ]]'
check "decide: a docs-only branch push does not build" '[[ $(decide push refs/heads/dw/x "$newer" "$c2") == "false false" ]]'
stable_tag() { decide "$@" > /dev/null; sed -n 's/^stable_tag=//p' "$work/decide.out"; }
signed_stable() { decide "$@" > /dev/null; sed -n 's/^signed_stable=//p' "$work/decide.out"; }
check "decide: only a final stable tag on main sets stable_tag=true" '[[ $(stable_tag push refs/tags/v0.1.0 "$c2" "") == true ]]'
check "decide: an rc, a dry run, a tag off main, main and a dispatch set stable_tag=false" \
  '[[ "$(stable_tag push refs/tags/v0.1.0-rc.1 "$c2" "") $(stable_tag push refs/tags/v0.0.0-rel8 "$c2" "") $(stable_tag push refs/tags/v0.1.0 "$side" "") $(stable_tag push refs/heads/main "$c2" "") $(stable_tag workflow_dispatch refs/tags/v0.1.0 "$c2" "")" == "false false false false false" ]]'
check "Blocker #6: decide sets signed_stable=true by default, false under DW_ALLOW_UNSIGNED_STABLE=1, true when DW_SIGNING_REQUIRED=1 overrides" \
  '[[ $(signed_stable push refs/tags/v0.1.0 "$c2" "") == true && $(DW_ALLOW_UNSIGNED_STABLE=1 signed_stable push refs/tags/v0.1.0 "$c2" "") == false && $(DW_ALLOW_UNSIGNED_STABLE=1 DW_SIGNING_REQUIRED=1 signed_stable push refs/tags/v0.1.0 "$c2" "") == true ]]'
signed_rc() { decide "$@" > /dev/null; sed -n 's/^signed_rc=//p' "$work/decide.out"; }
detached() { decide "$@" > /dev/null; sed -n 's/^detached=//p' "$work/decide.out"; }
check "decide: a candidate stays keyless by default (signed_rc=false, detached=false)" \
  '[[ $(signed_rc push refs/tags/v0.1.0-rc.1 "$c2" "") == false && $(detached push refs/tags/v0.1.0-rc.1 "$c2" "") == false ]]'
check "decide: DW_SIGN_RC=1 opts a candidate on main in to detached signing, never to the updater feed (signed_stable=false)" \
  '[[ $(DW_SIGN_RC=1 signed_rc push refs/tags/v0.1.0-rc.1 "$c2" "") == true && $(DW_SIGN_RC=1 detached push refs/tags/v0.1.0-rc.1 "$c2" "") == true && $(DW_SIGN_RC=1 signed_stable push refs/tags/v0.1.0-rc.1 "$c2" "") == false ]]'
check "decide: DW_SIGN_RC=1 leaves a candidate off main, a dry run, main and a dispatch alone" \
  '[[ "$(DW_SIGN_RC=1 detached push refs/tags/v0.1.0-rc.1 "$side" "") $(DW_SIGN_RC=1 detached push refs/tags/v0.0.0-rel8 "$c2" "") $(DW_SIGN_RC=1 detached push refs/heads/main "$c2" "") $(DW_SIGN_RC=1 detached workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" "")" == "false false false false" ]]'
check "decide: a stable tag is detached whatever DW_SIGN_RC says, and never signed_rc" \
  '[[ $(detached push refs/tags/v0.1.0 "$c2" "") == true && $(DW_SIGN_RC=1 signed_rc push refs/tags/v0.1.0 "$c2" "") == false && $(DW_ALLOW_UNSIGNED_STABLE=1 detached push refs/tags/v0.1.0 "$c2" "") == false ]]'
sign_macos() { decide "$@" > /dev/null; sed -n 's/^sign_macos=//p' "$work/decide.out"; }
rc_feed() { decide "$@" > /dev/null; sed -n 's/^rc_feed=//p' "$work/decide.out"; }
check "decide: every candidate on main gets CI's macOS signing by default (sign_macos=true), and stays not detached" \
  '[[ $(sign_macos push refs/tags/v0.1.0-rc.1 "$c2" "") == true && $(detached push refs/tags/v0.1.0-rc.1 "$c2" "") == false ]]'
check "decide: DW_RC_MACOS_SIGNING=0 turns candidate macOS signing off; DW_SIGN_RC=1 (the detached path) replaces it" \
  '[[ $(DW_RC_MACOS_SIGNING=0 sign_macos push refs/tags/v0.1.0-rc.1 "$c2" "") == false && $(DW_SIGN_RC=1 sign_macos push refs/tags/v0.1.0-rc.1 "$c2" "") == false && $(DW_RC_MACOS_SIGNING=1 sign_macos push refs/tags/v0.1.0-rc.1 "$c2" "") == true ]]'
check "decide: no CI macOS signing for a candidate off main, a dry run, main, a schedule or a dispatch" \
  '[[ "$(sign_macos push refs/tags/v0.1.0-rc.1 "$side" "") $(sign_macos push refs/tags/v0.0.0-rel8 "$c2" "") $(sign_macos push refs/heads/main "$c2" "") $(sign_macos schedule refs/heads/main "$c2" "") $(sign_macos workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" "")" == "false false false false false" ]]'
check "decide: a stable tag on main gets CI's macOS signing by default and stays detached, with the stable updater and no candidate feed" \
  '[[ "$(sign_macos push refs/tags/v0.1.0 "$c2" "") $(detached push refs/tags/v0.1.0 "$c2" "") $(signed_stable push refs/tags/v0.1.0 "$c2" "") $(rc_feed push refs/tags/v0.1.0 "$c2" "") $(DW_RC_UPDATER=1 rc_feed push refs/tags/v0.1.0 "$c2" "")" == "true true true false false" ]]'
check "decide: DW_RC_MACOS_SIGNING=0 and DW_SIGN_RC=1 leave a stable tag's CI macOS signing on" \
  '[[ "$(DW_RC_MACOS_SIGNING=0 sign_macos push refs/tags/v0.1.0 "$c2" "") $(DW_SIGN_RC=1 sign_macos push refs/tags/v0.1.0 "$c2" "")" == "true true" ]]'
check "decide: DW_STABLE_MACOS_LOCAL=1 leaves a stable tag's macOS app to the signer (still detached), and candidates alone" \
  '[[ "$(DW_STABLE_MACOS_LOCAL=1 sign_macos push refs/tags/v0.1.0 "$c2" "") $(DW_STABLE_MACOS_LOCAL=1 detached push refs/tags/v0.1.0 "$c2" "") $(DW_STABLE_MACOS_LOCAL=1 sign_macos push refs/tags/v0.1.0-rc.1 "$c2" "") $(DW_STABLE_MACOS_LOCAL=0 sign_macos push refs/tags/v0.1.0 "$c2" "")" == "false true true true" ]]'
check "decide: no CI macOS signing for a stable tag off main, an unsigned stable override or a stable tag dispatch" \
  '[[ "$(sign_macos push refs/tags/v0.1.0 "$side" "") $(DW_ALLOW_UNSIGNED_STABLE=1 sign_macos push refs/tags/v0.1.0 "$c2" "") $(DW_ALLOW_UNSIGNED_STABLE=1 DW_SIGNING_REQUIRED=1 sign_macos push refs/tags/v0.1.0 "$c2" "") $(sign_macos workflow_dispatch refs/tags/v0.1.0 "$c2" "")" == "false false true false" ]]'
check "decide: a vX.Y.Z-signcheck.N tag on main rehearses CI macOS signing and publishes nothing; off main or in another repository it signs nothing" \
  '[[ $(sign_macos push refs/tags/v0.0.0-signcheck.1 "$c2" "") == true && $(decide push refs/tags/v0.0.0-signcheck.1 "$c2" "") == "false true" && $(sign_macos push refs/tags/v0.0.0-signcheck.1 "$side" "") == false && $(sign_macos push refs/tags/v0.0.0-signcheck.1 "$c2" "" someone/dashwallet-desktop) == false && $(DW_RC_MACOS_SIGNING=0 sign_macos push refs/tags/v0.0.0-signcheck.1 "$c2" "") == false && $(sign_macos push refs/tags/v0.0.0-signcheck "$c2" "") == false ]]'
check "decide: every candidate CI signs on main gets the candidate update feed (rc_feed=true); DW_RC_UPDATER=0 turns it off" \
  '[[ $(rc_feed push refs/tags/v0.1.0-rc.1 "$c2" "") == true && $(DW_RC_UPDATER=0 rc_feed push refs/tags/v0.1.0-rc.1 "$c2" "") == false && $(DW_RC_UPDATER=1 rc_feed push refs/tags/v0.1.0-rc.1 "$c2" "") == true ]]'
check "decide: no candidate feed without CI macOS signing (DW_RC_MACOS_SIGNING=0, DW_SIGN_RC=1), off main, on a stable tag, a dry run, main, a schedule or a dispatch" \
  '[[ "$(DW_RC_MACOS_SIGNING=0 rc_feed push refs/tags/v0.1.0-rc.1 "$c2" "") $(DW_SIGN_RC=1 rc_feed push refs/tags/v0.1.0-rc.1 "$c2" "") $(rc_feed push refs/tags/v0.1.0-rc.1 "$side" "") $(rc_feed push refs/tags/v0.1.0 "$c2" "") $(rc_feed push refs/tags/v0.0.0-rel8 "$c2" "") $(rc_feed push refs/heads/main "$c2" "") $(rc_feed schedule refs/heads/main "$c2" "") $(rc_feed workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" "")" == "false false false false false false false false" ]]'
check "decide: a signcheck rehearsal signs the candidate feed too and publishes nothing" \
  '[[ $(rc_feed push refs/tags/v0.0.0-signcheck.1 "$c2" "") == true && $(decide push refs/tags/v0.0.0-signcheck.1 "$c2" "") == "false true" && $(DW_RC_UPDATER=0 rc_feed push refs/tags/v0.0.0-signcheck.1 "$c2" "") == false ]]'
mobile() { decide "$@" > /dev/null; sed -n 's/^mobile=//p' "$work/decide.out"; }
sign_android() { decide "$@" > /dev/null; sed -n 's/^sign_android=//p' "$work/decide.out"; }
check "decide: the phone apps build on a candidate, the schedule, a dispatch, a dry run, a signcheck and a branch" \
  '[[ "$(mobile push refs/tags/v0.1.0-rc.1 "$c2" "") $(mobile schedule refs/heads/main "$c2" "") $(mobile workflow_dispatch refs/heads/dw/x "$c2" "") $(mobile workflow_dispatch refs/heads/main "$c2" "") $(mobile push refs/tags/v0.0.0-rel8 "$c2" "") $(mobile push refs/tags/v0.0.0-signcheck.1 "$c2" "") $(mobile push refs/heads/dw/x "$code" "$c2")" == "true true true true true true true" ]]'
check "decide: no phone apps on a stable tag (on main or off it, signed or not), a signed candidate, a push to main, a pull request or a docs-only push" \
  '[[ "$(mobile push refs/tags/v0.1.0 "$c2" "") $(mobile push refs/tags/v0.1.0 "$side" "") $(DW_ALLOW_UNSIGNED_STABLE=1 mobile push refs/tags/v0.1.0 "$c2" "") $(DW_SIGN_RC=1 mobile push refs/tags/v0.1.0-rc.1 "$c2" "") $(mobile push refs/heads/main "$c2" "$c1") $(mobile pull_request refs/pull/9/merge "$code" "$c2") $(mobile push refs/heads/dw/x "$newer" "$c2")" == "false false false false false false false" ]]'
check "decide: CI's Android key signs a keyless candidate on main (sign_android), whatever DW_RC_MACOS_SIGNING says, and a signcheck rehearsal" \
  '[[ "$(sign_android push refs/tags/v0.1.0-rc.1 "$c2" "") $(DW_RC_MACOS_SIGNING=0 sign_android push refs/tags/v0.1.0-rc.1 "$c2" "") $(sign_android push refs/tags/v0.0.0-signcheck.1 "$c2" "")" == "true true true" ]]'
check "decide: no Android signing off main, on a signed candidate, a stable tag, a dry run, main, a schedule, a dispatch or a signcheck elsewhere" \
  '[[ "$(sign_android push refs/tags/v0.1.0-rc.1 "$side" "") $(DW_SIGN_RC=1 sign_android push refs/tags/v0.1.0-rc.1 "$c2" "") $(sign_android push refs/tags/v0.1.0 "$c2" "") $(sign_android push refs/tags/v0.0.0-rel8 "$c2" "") $(sign_android push refs/heads/main "$c2" "") $(sign_android schedule refs/heads/main "$c2" "") $(sign_android workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" "") $(sign_android push refs/tags/v0.0.0-signcheck.1 "$side" "") $(sign_android push refs/tags/v0.0.0-signcheck.1 "$c2" "" someone/dashwallet-desktop)" == "false false false false false false false false false" ]]'
check "decide: under DECIDE_DEFER=true (a release tag's run is unfinished) the schedule and a dispatch on main build nothing, phone apps included" \
  '[[ "$(DECIDE_DEFER=true decide schedule refs/heads/main "$c2" "") $(DECIDE_DEFER=true decide workflow_dispatch refs/heads/main "$c2" "") $(DECIDE_DEFER=true mobile schedule refs/heads/main "$c2" "") $(DECIDE_DEFER=true mobile workflow_dispatch refs/heads/main "$c2" "")" == "false false false false false false" ]]'
check "decide: DECIDE_DEFER=true never stops a tag, a dispatch on another ref or a pull request" \
  '[[ "$(DECIDE_DEFER=true decide push refs/tags/v0.1.0-rc.1 "$c2" "") $(DECIDE_DEFER=true mobile push refs/tags/v0.1.0-rc.1 "$c2" "") $(DECIDE_DEFER=true decide workflow_dispatch refs/heads/dw/x "$c2" "") $(DECIDE_DEFER=true decide pull_request refs/pull/9/merge "$code" "$c2")" == "true true true false true false true" ]]'
check "decide: a docs-only pull request does not build" '[[ $(decide pull_request refs/pull/9/merge "$newer" "$c2") == "false false" ]]'
check "decide: a code change builds" '[[ $(decide push refs/heads/dw/x "$code" "$c2") == "false true" ]]'
check "decide: a docs-only push after a code push on the branch still builds (measured from main, not the last push)" '[[ $(decide push refs/heads/dw/x "$docsafter" "$code") == "false true" ]]'
check "decide: moving a source file into docs/ is a code change" '[[ $(decide pull_request refs/pull/9/merge "$moved" "$code") == "false true" ]]'
check "decide: a pull request with no known base builds" '[[ $(decide pull_request refs/pull/9/merge "$newer" "") == "false true" ]]'
check "decide: a docs-only change on a tag still builds" '[[ $(decide push refs/tags/v0.1.0 "$newer" "$c2") == "false true" ]]'

# --- End-to-end detached-sigs pipeline: macos-detached-sig.py, verify-minisign.py, osslsigncode, gpg, release-attach.sh -> release-publish.sh
missing_e2e_tools=()
for tool in python3 openssl gpg osslsigncode; do
  command -v "$tool" >/dev/null 2>&1 || missing_e2e_tools+=("$tool")
done
if ((${#missing_e2e_tools[@]})); then
  if [[ -n "${CI:-}" ]]; then
    echo "FAIL release-attach e2e: missing required tools in CI: ${missing_e2e_tools[*]}"
    fail=1
  else
    echo "SKIP release-attach e2e: missing tools: ${missing_e2e_tools[*]}"
  fi
else
  e2e=$work/detached-e2e
  mkdir -p "$e2e/unsigned" "$e2e/sigs" "$e2e/work" "$e2e/attached"
  python3 - "$e2e" "$here" <<'PY'
import base64, hashlib, json, os, shutil, struct, subprocess, sys, tempfile
from pathlib import Path

e2e = Path(sys.argv[1])
here = Path(sys.argv[2])
ver = "0.1.0"
unsigned = e2e / "unsigned"
sigs = e2e / "sigs"
wk = e2e / "work"

# 1. Create unchanged Linux + SBOM CI files
for suf in ("linux-x86_64.AppImage", "linux-amd64.deb", "linux-x86_64.flatpak", "sbom-rust.cdx.json", "sbom-npm.cdx.json"):
    (unsigned / f"dashpay-desktop-{ver}-{suf}").write_bytes(f"ci-{suf}\n".encode())

# 2. Create minimal valid PE32+ Windows installer, sign with throwaway cert, extract detached PEM
def make_minimal_pe() -> bytes:
    dos = bytearray(0x80)
    dos[0:2] = b"MZ"
    struct.pack_into("<I", dos, 0x3C, 0x80)
    coff = struct.pack("<HHIIIHH", 0x8664, 1, 0, 0, 0, 240, 0x0022)
    opt = bytearray(240)
    struct.pack_into("<H", opt, 0, 0x20B)
    struct.pack_into("<I", opt, 16, 0x1000)
    struct.pack_into("<Q", opt, 24, 0x140000000)
    struct.pack_into("<I", opt, 32, 0x1000)
    struct.pack_into("<I", opt, 36, 0x200)
    struct.pack_into("<HH", opt, 40, 6, 0)
    struct.pack_into("<HH", opt, 48, 6, 0)
    struct.pack_into("<I", opt, 56, 0x2000)
    struct.pack_into("<I", opt, 60, 0x200)
    struct.pack_into("<H", opt, 68, 3)
    struct.pack_into("<I", opt, 108, 16)
    sec = struct.pack("<8sIIIIIIHHI", b".text\x00\x00\x00", 0x200, 0x1000, 0x200, 0x200, 0, 0, 0, 0, 0x60000020)
    hdrs = (bytes(dos) + b"PE\x00\x00" + coff + bytes(opt) + sec).ljust(0x200, b"\x00")
    return hdrs + b"\xC3" + b"\x90" * (0x200 - 1)

win_name = f"dashpay-desktop-{ver}-windows-x64-setup.exe"
(unsigned / win_name).write_bytes(make_minimal_pe())
win_key = wk / "win.key"; win_cert = wk / "win.crt"; win_cnf = wk / "win.cnf"
# Use a config file instead of -addext so macOS system LibreSSL 3.3.6 and OpenSSL 1.1/3/4 all work.
win_cnf.write_text(
    "[req]\ndistinguished_name = dn\nx509_extensions = ext\nprompt = no\n"
    "[dn]\nO = Dash Core Test Org, Inc.\nCN = Dash Core Test Signer\n"
    "[ext]\nextendedKeyUsage = codeSigning, 1.3.6.1.4.1.311.97.1.0, 1.3.6.1.4.1.311.97.11.22.33.44\n"
)
subprocess.run([
    "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
    "-keyout", str(win_key), "-out", str(win_cert), "-days", "2",
    "-config", str(win_cnf), "-extensions", "ext",
], check=True, capture_output=True)
(sigs / "win").mkdir(parents=True)
win_signed = wk / win_name
subprocess.run(["osslsigncode", "sign", "-certs", str(win_cert), "-key", str(win_key), "-h", "sha256",
                "-in", str(unsigned / win_name), "-out", str(win_signed)], check=True, capture_output=True)
subprocess.run(["osslsigncode", "extract-signature", "-pem", "-in", str(win_signed),
                "-out", str(sigs / "win" / f"{win_name}.pem")], check=True, capture_output=True)

# 3. Create synthetic universal FAT (x86_64 + arm64) macOS .app (unsigned ad-hoc vs signed+stapled), extract detached sigs
def make_slice(cputype: int, cs_blob: bytes, code_byte: bytes = b"\x90") -> bytes:
    text_body = code_byte * 256
    linkedit_pre = b"\xAA" * 64
    dataoff = 192 + len(text_body) + len(linkedit_pre)
    le_fileoff = 192 + len(text_body)
    le_filesize = len(linkedit_pre) + len(cs_blob)
    le_vmsize = ((le_filesize + 4095) // 4096) * 4096
    hdr = struct.pack("<8I", 0xFEEDFACF, cputype, 3, 2, 3, 160, 0, 0)
    seg_text = struct.pack("<2I16s4Q4I", 0x19, 72, b"__TEXT", 0x100000000, 4096, 0, le_fileoff, 5, 5, 0, 0)
    seg_le = struct.pack("<2I16s4Q4I", 0x19, 72, b"__LINKEDIT", 0x100001000, le_vmsize, le_fileoff, le_filesize, 1, 1, 0, 0)
    lc_cs = struct.pack("<4I", 0x1D, 16, dataoff, len(cs_blob))
    return hdr + seg_text + seg_le + lc_cs + text_body + linkedit_pre + cs_blob

def make_superblob(cms_payload: bytes) -> bytes:
    bw = struct.pack(">2I", 0xFADE0B01, 8 + len(cms_payload)) + cms_payload
    return struct.pack(">3I2I", 0xFADE0CC0, 20 + len(bw), 1, 0x00010000, 20) + bw

def make_fat(s1: bytes, s2: bytes) -> bytes:
    off1 = 4096
    off2 = ((off1 + len(s1) + 4095) // 4096) * 4096
    buf = bytearray(off2 + len(s2))
    struct.pack_into(">2I", buf, 0, 0xCAFEBABE, 2)
    struct.pack_into(">5I", buf, 8, 0x01000007, 3, off1, len(s1), 12)
    struct.pack_into(">5I", buf, 28, 0x0100000C, 3, off2, len(s2), 12)
    buf[off1:off1+len(s1)] = s1
    buf[off2:off2+len(s2)] = s2
    return bytes(buf)

u_app = wk / "unsigned-app/DashPay Desktop.app"
s_app = wk / "signed-app/DashPay Desktop.app"
for d in (u_app, s_app):
    (d / "Contents/MacOS").mkdir(parents=True)
    (d / "Contents/Info.plist").write_text("<plist/>")
adhoc = make_superblob(b"")
cms = make_superblob(b"APPLE-DEV-ID-CMS-PAYLOAD" * 16)
(u_app / "Contents/MacOS/dashpay-desktop").write_bytes(make_fat(make_slice(0x01000007, adhoc), make_slice(0x0100000C, adhoc)))
(s_app / "Contents/MacOS/dashpay-desktop").write_bytes(make_fat(make_slice(0x01000007, cms), make_slice(0x0100000C, cms)))
(s_app / "Contents/_CodeSignature").mkdir()
(s_app / "Contents/_CodeSignature/CodeResources").write_text("<plist>codesig</plist>")
(s_app / "Contents/CodeResources").write_bytes(b"APPLE-STAPLER-TICKET")

subprocess.run(["python3", str(here / "macos-detached-sig.py"), "pack-app", str(u_app),
                str(unsigned / f"dashpay-desktop-{ver}-macos-unsigned.tar.gz")], check=True, capture_output=True)
(unsigned / f"dashpay-desktop-{ver}-macos-universal.dmg").write_bytes(b"unsigned-dmg")
subprocess.run(["python3", str(here / "macos-detached-sig.py"), "extract",
                str(u_app), str(s_app), str(sigs / "osx/DashPay Desktop.app")], check=True, capture_output=True)

# Verify tampering 1 byte of __TEXT is refused by extract
t_app = wk / "tampered-app/DashPay Desktop.app"
shutil.copytree(s_app, t_app)
(t_app / "Contents/MacOS/dashpay-desktop").write_bytes(make_fat(make_slice(0x01000007, cms, b"\x91"), make_slice(0x0100000C, cms)))
tamper_res = subprocess.run(["python3", str(here / "macos-detached-sig.py"), "extract",
                             str(u_app), str(t_app), str(wk / "bad-sigs")], capture_output=True)
assert tamper_res.returncode != 0, "extract must refuse modified __TEXT bytes"

# Pack expected deterministic signed .app.tar.gz and synthetic signed .dmg
signed_app_tar = wk / f"dashpay-desktop-{ver}-macos-universal.app.tar.gz"
subprocess.run(["python3", str(here / "macos-detached-sig.py"), "pack-app", str(s_app), str(signed_app_tar)], check=True, capture_output=True)
signed_dmg = wk / f"dashpay-desktop-{ver}-macos-universal.dmg"
signed_dmg.write_bytes(b"signed-notarized-dmg")

# Write unsigned.SHA256SUMS in both unsigned/ (CI copy) and sigs/ (signer copy)
def sha256_file(p: Path) -> str:
    return hashlib.sha256(p.read_bytes()).hexdigest()

u_lines = [f"{sha256_file(p)}  {p.name}\n" for p in sorted(unsigned.iterdir(), key=lambda x: x.name)]
u_text = "".join(u_lines)
(unsigned / "unsigned.SHA256SUMS").write_text(u_text)
(sigs / "unsigned.SHA256SUMS").write_text(u_text)

# 4. Sign updater latest.json with pure-Python RFC 8032 Ed25519 (zero openssl Ed25519 CLI dependency;
#    works identically on macOS LibreSSL/OpenSSL 1.1.1w and Linux) and cross-check RFC 8032 §7.1 vectors.
import importlib.util
vm_spec = importlib.util.spec_from_file_location("vm", str(here / "verify-minisign.py"))
vm = importlib.util.module_from_spec(vm_spec); vm_spec.loader.exec_module(vm)

# Blocker #3 / L2: Cross-check pure-Python Ed25519 verifier against 4 official RFC 8032 §7.1 vectors
# (vectors 1-3 + SHA(abc)) and verify small-order identity and torsion-shifted keys are rejected.
rfc_vectors = [
    ("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", "",
     "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"),
    ("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", "72",
     "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"),
    ("fc51cd8e6218a1a38da47ed00230f0580816ed13ba3303ac5deb911548908025", "af82",
     "6291d657deec24024827e69c3abe01a30ce548a284743a445e3680d7db5ac3ac18ff9b538d16f290ae67f760984dc6594a7c15e9716ed28dc027beceea1ec40a"),
    ("ec172b93ad5e563bf4932c70e1245034c35467ef2efd4d64ebf819683467e2bf",
     "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f",
     "dc2a4459e7369633a52b1bf277839a00201009a3efbf3ecb69bea2186c26b58909351fc9ac90b3ecfdfbc7c66431e0303dca179c138ac17ad9bef1177331a704"),
]
for vpub, vmsg, vsig in rfc_vectors:
    assert vm.ed25519_verify(bytes.fromhex(vpub), bytes.fromhex(vmsg), bytes.fromhex(vsig)), "RFC 8032 vector failed"
ident_pt = (1).to_bytes(32, "little")
assert not vm.ed25519_verify(ident_pt, b"anything", ident_pt + bytes(32)), "identity pubkey must be rejected"

def ed_encode_point(pt):
    x, y, z, _ = pt
    zi = pow(z, vm._P - 2, vm._P)
    rx, ry = (x * zi) % vm._P, (y * zi) % vm._P
    return (ry | ((rx & 1) << 255)).to_bytes(32, "little")

def ed_keypair(seed: bytes):
    h = hashlib.sha512(seed).digest()
    a = int.from_bytes(h[:32], "little")
    a &= (1 << 254) - 8
    a |= 1 << 254
    return seed, a, h[32:], ed_encode_point(vm._ed_scalar_mul(vm._B, a))

def ed_sign(kp, msg: bytes) -> bytes:
    _, a, prefix, pub = kp
    r = int.from_bytes(hashlib.sha512(prefix + msg).digest(), "little") % vm._L
    r_enc = ed_encode_point(vm._ed_scalar_mul(vm._B, r))
    k = int.from_bytes(hashlib.sha512(r_enc + pub + msg).digest(), "little") % vm._L
    s = (r + k * a) % vm._L
    return r_enc + s.to_bytes(32, "little")

def make_minisign_pub(kid: bytes, pub: bytes) -> str:
    return base64.b64encode(
        f"untrusted comment: minisign public key: {kid[::-1].hex().upper()}\n"
        f"{base64.b64encode(b'Ed' + kid + pub).decode()}\n".encode()
    ).decode()

def minisign_with_kp(kp, kid: bytes, p: Path, version: str) -> str:
    digest = hashlib.blake2b(p.read_bytes(), digest_size=64).digest()
    art_sig = ed_sign(kp, digest)
    tc = f"timestamp:1700000000\tfile:{p.name}\tversion:{version}"
    gsig = ed_sign(kp, art_sig + tc.encode())
    box = (
        "untrusted comment: signature from tauri secret key\n"
        + base64.b64encode(b"ED" + kid + art_sig).decode() + "\n"
        + f"trusted comment: {tc}\n"
        + base64.b64encode(gsig).decode() + "\n"
    )
    return base64.b64encode(box.encode()).decode()

kp1 = ed_keypair(bytes(range(32)))
kp2 = ed_keypair(bytes(range(32, 64)))
key_id = bytes.fromhex("8877665544332211")  # key ID 1122334455667788 (non-retired)
retired_kid = bytes.fromhex("217b523b962b32ed")  # ED322B963B527B21 (retired CI key)
retired_ed25519 = bytes.fromhex("5482c426fb97af310e6cccdb492b20e0fa2fa94dc9bc0424066ecd7e1a144152")
# L2: Torsion-shifted retired key A' = A_retired + T8 (must be rejected by prime-order subgroup check)
t8_pt = None
for y_cand in range(2, 10000):
    pt_cand = vm._ed_decode_point(y_cand.to_bytes(32, "little"))
    if pt_cand is None:
        continue
    q_cand = vm._ed_scalar_mul(pt_cand, vm._L)
    if ed_encode_point(q_cand) != ident_pt and ed_encode_point(vm._ed_scalar_mul(q_cand, 4)) != ident_pt:
        t8_pt = q_cand
        break
assert t8_pt is not None
torsion_retired_ed25519 = ed_encode_point(vm._ed_point_add(vm._ed_decode_point(retired_ed25519), t8_pt))
# Also prove kp1's torsion-shifted A' = A1 + T8 cannot forge a signature accepted by ed25519_verify
a1_shifted = ed_encode_point(vm._ed_point_add(vm._ed_decode_point(kp1[3]), t8_pt))
for trial in range(16):
    r_pt = vm._ed_point_add(vm._ed_scalar_mul(vm._B, trial + 1), vm._ed_scalar_mul(t8_pt, trial % 8))
    r_enc = ed_encode_point(r_pt)
    k_val = int.from_bytes(hashlib.sha512(r_enc + a1_shifted + b"msg").digest(), "little") % vm._L
    s_val = ((trial + 1) + k_val * kp1[1]) % vm._L
    assert not vm.ed25519_verify(a1_shifted, b"msg", r_enc + s_val.to_bytes(32, "little")), "torsion-shifted key must be rejected"

(wk / "tauri.conf.json").write_text(json.dumps({"plugins": {"updater": {"pubkey": make_minisign_pub(key_id, kp1[3])}}}))
(wk / "tauri-retired.conf.json").write_text(json.dumps({"plugins": {"updater": {"pubkey": make_minisign_pub(retired_kid, kp1[3])}}}))
(wk / "tauri-relabelled-retired.conf.json").write_text(json.dumps({"plugins": {"updater": {"pubkey": make_minisign_pub(key_id, retired_ed25519)}}}))
(wk / "tauri-torsion-retired.conf.json").write_text(json.dumps({"plugins": {"updater": {"pubkey": make_minisign_pub(key_id, torsion_retired_ed25519)}}}))
# Test-owned placeholder signing-identities.json (never rely on production docs/release/signing-identities.json staying unpopulated)
(wk / "identities-placeholder.json").write_text(json.dumps({
    "schema": 1,
    "pgp_fingerprint": "REPLACE_WITH_40_HEX_PRIMARY_PGP_FINGERPRINT",
    "apple_team_id": "REPLACE_WITH_10_CHAR_APPLE_TEAM_ID",
    "windows_leaf_sha256": "sha256:REPLACE_WITH_64_HEX_WINDOWS_LEAF_CERT_SHA256",
}, indent=2) + "\n")

# Real Tauri CLI (@tauri-apps/cli 2.12.1) minisign fixture: exercises verify-minisign.py against
# genuine Tauri-emitted prehashing (BLAKE2b-512), envelope framing, trusted-comment signing, and
# pure-Python RFC 8032 Ed25519 verification on BOTH Linux and macOS without needing Node/pnpm in CI.
#
# How this public fixture was generated (throwaway private key discarded immediately after signing):
#   pnpm --dir apps/desktop tauri signer generate --ci -p '' -w /tmp/test.key
#   printf 'tauri-real-fixture-appimage-v0.1.0\n' > /tmp/dashpay-desktop-0.1.0-linux-x86_64.AppImage
#   printf 'tauri-real-fixture-windows-v0.1.0\n'  > /tmp/dashpay-desktop-0.1.0-windows-x64-setup.exe
#   printf 'tauri-real-fixture-macos-v0.1.0\n'    > /tmp/dashpay-desktop-0.1.0-macos-universal.app.tar.gz
#   pnpm --dir apps/desktop tauri signer sign --private-key-path /tmp/test.key --password '' --app-version 0.1.0 <each-file>
tauri_real_dir = wk / "tauri-real-fixture"
tauri_real_dir.mkdir()
tauri_real_pub = (
    "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDNERDExMzAwN0Y1Rjg1QkUK"
    "UldTK2hWOS9BQlBSUFVmS1dEdzQrTGFjWk91N1lPVk5ZQ3JORWFYdFh3b2d3cWZGcmVML096NjMK"
)
tauri_real_files = {
    "dashpay-desktop-0.1.0-linux-x86_64.AppImage": (
        b"tauri-real-fixture-appimage-v0.1.0\n",
        "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTK2hWOS9BQlBSUFJxN1RtVTBSN2tOM2t0cmc0ZXYwMGVsdWNiMTVnWUdPQTlzWGtqUkNXRnltT1ZZb01jRkVJU1lJeGVxbGgzVSs1dVRxR01xLzl4TEhEK3YvekJmaHdBPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk1NTU2Mjg2CWZpbGU6ZGFzaC13YWxsZXQtMC4xLjAtbGludXgteDg2XzY0LkFwcEltYWdlCXZlcnNpb246MC4xLjAKN1ZETUxOdHYwc01vUGVzMnptbENHa0xGY1RONWVqQm5zOVhPVUUvUGloOEgxQnhLT0N6SFliQXJEUW91NGp4eHE1MS91ZUhoUzdkbzdKQ3BkREVSQWc9PQo=",
    ),
    "dashpay-desktop-0.1.0-windows-x64-setup.exe": (
        b"tauri-real-fixture-windows-v0.1.0\n",
        "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTK2hWOS9BQlBSUGVtQkNCSUxxTjFtKy82WXFTMFBzMVhzTzJnOHNHWTBNeWthM2gwcXMrV2d2MmdNcTBQN2FTdlFYQWNyL0lSVjJ3SUpZYWlETUNsUWdadWZjdFlZaVF3PQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk1NTU2Mjg2CWZpbGU6ZGFzaC13YWxsZXQtMC4xLjAtd2luZG93cy14NjQtc2V0dXAuZXhlCXZlcnNpb246MC4xLjAKSGl4SzdWUXU5WVRjUXVyK0x4eU1FRnVqeFg4ZXUvbXJLWjlmRUUwaHZabW5jRzdBdkx0VWZpRGtCN1dlN0tGUy9saFkwVTVGVHBHcnRucGJWbUVERFE9PQo=",
    ),
    "dashpay-desktop-0.1.0-macos-universal.app.tar.gz": (
        b"tauri-real-fixture-macos-v0.1.0\n",
        "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTK2hWOS9BQlBSUGNhQkJkdmxpY2orWXRub1NtSjlWRVA1SnBDajkzQVN1SG5KYW05eW9HS3lBUTNBQ2VHL3RwUXZialMvclQ4Vlg3YVNuaDFtSUVhaTF0c0VvODFPMmdNPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk1NTU2Mjg3CWZpbGU6ZGFzaC13YWxsZXQtMC4xLjAtbWFjb3MtdW5pdmVyc2FsLmFwcC50YXIuZ3oJdmVyc2lvbjowLjEuMApCRTRIMVNkWFcrWEREbElpeEZ6MVp3SGhtNWc4S3JWM04xUlUvSWZ5RUZGUWF1aFE0eURjTDc4cGRwRVkxcE9DbTlFRHN1Yzc2bjFKWEFqVklCc3lBUT09Cg==",
    ),
}
for fname, (fbytes, _) in tauri_real_files.items():
    (tauri_real_dir / fname).write_bytes(fbytes)
real_base_url = f"https://github.com/o/r/releases/download/v{ver}"
(tauri_real_dir / "latest.json").write_text(json.dumps({
    "version": ver,
    "platforms": {
        "linux-x86_64-appimage": {"url": f"{real_base_url}/dashpay-desktop-{ver}-linux-x86_64.AppImage", "signature": tauri_real_files["dashpay-desktop-0.1.0-linux-x86_64.AppImage"][1]},
        "windows-x86_64-nsis": {"url": f"{real_base_url}/dashpay-desktop-{ver}-windows-x64-setup.exe", "signature": tauri_real_files["dashpay-desktop-0.1.0-windows-x64-setup.exe"][1]},
        "darwin-aarch64-app": {"url": f"{real_base_url}/dashpay-desktop-{ver}-macos-universal.app.tar.gz", "signature": tauri_real_files["dashpay-desktop-0.1.0-macos-universal.app.tar.gz"][1]},
        "darwin-x86_64-app": {"url": f"{real_base_url}/dashpay-desktop-{ver}-macos-universal.app.tar.gz", "signature": tauri_real_files["dashpay-desktop-0.1.0-macos-universal.app.tar.gz"][1]},
    },
}, indent=2) + "\n")
(tauri_real_dir / "pubkey.b64").write_text(tauri_real_pub)
# Also build a comment-tampered variant of latest.json (1-char change in trusted comment)
tampered_box = base64.b64decode(tauri_real_files["dashpay-desktop-0.1.0-linux-x86_64.AppImage"][1]).decode()
tampered_box = tampered_box.replace("timestamp:1795556286", "timestamp:1795556287")
tampered_latest = json.loads((tauri_real_dir / "latest.json").read_text())
tampered_latest["platforms"]["linux-x86_64-appimage"]["signature"] = base64.b64encode(tampered_box.encode()).decode()
(tauri_real_dir / "latest-badtc.json").write_text(json.dumps(tampered_latest, indent=2) + "\n")

# Temporary placeholder & populated Windows CA bundle fixtures (never assume docs/release/windows-ca.pem stays unpopulated)
(wk / "windows-ca-placeholder.pem").write_text(
    "# Placeholder template mentioning -----BEGIN CERTIFICATE----- in a comment only.\n"
    "# Replace with real CA certificates before 1.0.\n"
)
(wk / "windows-ca-populated.pem").write_text(
    "# Populated test Windows CA bundle (mirrors release owner committing real CA certs)\n"
    + (wk / "win.crt").read_text()
)

def minisign_file(p: Path, version: str) -> str:
    return minisign_with_kp(kp1, key_id, p, version)

# Blocker #5: Verify fixed golden SHA-256 of pack-app across Python 3.12/3.14/3.15 (compresslevel=9)
g_app = wk / "golden/DashPay Desktop.app"
(g_app / "Contents/MacOS").mkdir(parents=True)
(g_app / "Contents/Info.plist").write_bytes(b"<plist>golden-v1</plist>\n")
g_exe = g_app / "Contents/MacOS/dashpay-desktop"
g_exe.write_bytes(b"\xcf\xfa\xed\xfeGOLDEN-PAYLOAD\n")
g_exe.chmod(0o755)
g_tar = wk / "golden.tar.gz"
subprocess.run(["python3", str(here / "macos-detached-sig.py"), "pack-app", str(g_app), str(g_tar)], check=True, capture_output=True)
got_golden = sha256_file(g_tar)
want_golden = "1f3ade988cd77b7386e528fec497f306657515253c9416fc703e29134ddea34a"
assert got_golden == want_golden, f"pack-app golden digest mismatch: got {got_golden}, want {want_golden}"

# A validly minisign-signed stable latest.json: no stable release may carry one (release-attach refuses it).
latest_path = wk / "latest.json"
base_url = f"https://github.com/o/r/releases/download/v{ver}"
latest = {
    "version": ver,
    "platforms": {
        "linux-x86_64-appimage": {"url": f"{base_url}/dashpay-desktop-{ver}-linux-x86_64.AppImage", "signature": minisign_file(unsigned / f"dashpay-desktop-{ver}-linux-x86_64.AppImage", ver)},
        "windows-x86_64-nsis": {"url": f"{base_url}/{win_name}", "signature": minisign_file(win_signed, ver)},
        "darwin-aarch64-app": {"url": f"{base_url}/{signed_app_tar.name}", "signature": minisign_file(signed_app_tar, ver)},
        "darwin-x86_64-app": {"url": f"{base_url}/{signed_app_tar.name}", "signature": minisign_file(signed_app_tar, ver)},
    },
}
latest_path.write_text(json.dumps(latest, indent=2) + "\n")

# Compute real Windows leaf cert SHA-256 for M4 pinning test + sign a different PE32+ for wrong-.pem test
win_fp_out = subprocess.check_output(["openssl", "x509", "-in", str(wk / "win.crt"), "-noout", "-fingerprint", "-sha256"], text=True)
win_leaf_sha = "sha256:" + win_fp_out.split("=")[1].strip().replace(":", "").lower()
(wk / "win.leaf").write_text(win_leaf_sha)

other_pe = bytearray((unsigned / win_name).read_bytes())
other_pe[-1] ^= 0xFF
other_pe_path = wk / "other.exe"
other_pe_path.write_bytes(bytes(other_pe))
other_signed = wk / "other-signed.exe"
subprocess.run(["osslsigncode", "sign", "-certs", str(wk / "win.crt"), "-key", str(wk / "win.key"),
                "-h", "sha256", "-in", str(other_pe_path), "-out", str(other_signed)], check=True, capture_output=True)
subprocess.run(["osslsigncode", "extract-signature", "-pem", "-in", str(other_signed),
                "-out", str(wk / "other.exe.pem")], check=True, capture_output=True)

# windows_signer: another signer's signature that carries the pinned publisher's certificate as a bystander
evil_cnf = wk / "evil.cnf"
evil_cnf.write_text(
    "[req]\ndistinguished_name = dn\nx509_extensions = ext\nprompt = no\n"
    "[dn]\nCN = Another Signer\n"
    "[ext]\nextendedKeyUsage = codeSigning\n"
)
subprocess.run([
    "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
    "-keyout", str(wk / "evil.key"), "-out", str(wk / "evil.crt"), "-days", "2",
    "-config", str(evil_cnf), "-extensions", "ext",
], check=True, capture_output=True)
planted_signed = wk / "planted-signed.exe"
subprocess.run(["osslsigncode", "sign", "-certs", str(wk / "evil.crt"), "-key", str(wk / "evil.key"),
                "-ac", str(wk / "win.crt"), "-h", "sha256", "-in", str(unsigned / win_name),
                "-out", str(planted_signed)], check=True, capture_output=True)
subprocess.run(["osslsigncode", "extract-signature", "-pem", "-in", str(planted_signed),
                "-out", str(wk / "planted.exe.pem")], check=True, capture_output=True)
(wk / "win-and-evil.pem").write_text((wk / "win.crt").read_text() + (wk / "evil.crt").read_text())

# windows_signer: an impostor, a certificate of another key with the pinned organization and EKU that no pinned root issued
impostor_cnf = wk / "impostor.cnf"
impostor_cnf.write_text(win_cnf.read_text())
subprocess.run([
    "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
    "-keyout", str(wk / "impostor.key"), "-out", str(wk / "impostor.crt"), "-days", "2",
    "-config", str(impostor_cnf), "-extensions", "ext",
], check=True, capture_output=True)
impostor_signed = wk / "impostor-signed.exe"
subprocess.run(["osslsigncode", "sign", "-certs", str(wk / "impostor.crt"), "-key", str(wk / "impostor.key"),
                "-h", "sha256", "-in", str(unsigned / win_name), "-out", str(impostor_signed)], check=True, capture_output=True)
subprocess.run(["osslsigncode", "extract-signature", "-pem", "-in", str(impostor_signed),
                "-out", str(wk / "impostor.exe.pem")], check=True, capture_output=True)

# Timestamps without a network: osslsigncode's built-in authority, one under a root the tests pin and one not
for name in ("tsa", "tsa-other"):
    cnf = wk / f"{name}.cnf"
    cnf.write_text(
        "[req]\ndistinguished_name = dn\nx509_extensions = ext\nprompt = no\n"
        f"[dn]\nCN = Test {name}\n"
        "[ext]\nkeyUsage = critical, digitalSignature\nextendedKeyUsage = critical, timeStamping\n"
    )
    subprocess.run([
        "openssl", "req", "-x509", "-newkey", "rsa:2048", "-nodes",
        "-keyout", str(wk / f"{name}.key"), "-out", str(wk / f"{name}.crt"), "-days", "2",
        "-config", str(cnf), "-extensions", "ext",
    ], check=True, capture_output=True)
    subprocess.run(["osslsigncode", "sign", "-certs", str(wk / "win.crt"), "-key", str(wk / "win.key"), "-h", "sha256",
                    "-TSA-certs", str(wk / f"{name}.crt"), "-TSA-key", str(wk / f"{name}.key"),
                    "-in", str(unsigned / win_name), "-out", str(wk / f"{name}-signed.exe")], check=True, capture_output=True)
(wk / "win-and-tsa.pem").write_text((wk / "win.crt").read_text() + (wk / "tsa.crt").read_text())

# Two signatures on one installer: another signer's primary over the pinned signer's, and the reverse
subprocess.run(["osslsigncode", "sign", "-nest", "-certs", str(wk / "win.crt"), "-key", str(wk / "win.key"), "-h", "sha256",
                "-in", str(planted_signed), "-out", str(wk / "nested-under-other.exe")], check=True, capture_output=True)
subprocess.run(["osslsigncode", "sign", "-nest", "-certs", str(wk / "evil.crt"), "-key", str(wk / "evil.key"), "-h", "sha256",
                "-in", str(win_signed), "-out", str(wk / "other-nested-under-pinned.exe")], check=True, capture_output=True)

# Wrong-version and wrong-key minisign latest.json fixtures
latest_badver = json.loads(latest_path.read_text())
latest_badver["platforms"]["linux-x86_64-appimage"]["signature"] = minisign_file(unsigned / f"dashpay-desktop-{ver}-linux-x86_64.AppImage", "0.0.9")
(wk / "latest-badver.json").write_text(json.dumps(latest_badver, indent=2) + "\n")

latest_badkey = json.loads(latest_path.read_text())
latest_badkey["platforms"]["linux-x86_64-appimage"]["signature"] = minisign_with_kp(kp2, key_id, unsigned / f"dashpay-desktop-{ver}-linux-x86_64.AppImage", ver)
(wk / "latest-badkey.json").write_text(json.dumps(latest_badkey, indent=2) + "\n")

latest_badurl = json.loads(latest_path.read_text())
latest_badurl["platforms"]["darwin-aarch64-app"]["url"] = f"{base_url}/{win_name}"
(wk / "latest-badurl.json").write_text(json.dumps(latest_badurl, indent=2) + "\n")

# 5. Write final SHA256SUMS over all 8 files and PGP-sign with throwaway key
final_entries = [
    unsigned / f"dashpay-desktop-{ver}-linux-amd64.deb",
    unsigned / f"dashpay-desktop-{ver}-linux-x86_64.AppImage",
    unsigned / f"dashpay-desktop-{ver}-linux-x86_64.flatpak",
    signed_app_tar,
    signed_dmg,
    unsigned / f"dashpay-desktop-{ver}-sbom-npm.cdx.json",
    unsigned / f"dashpay-desktop-{ver}-sbom-rust.cdx.json",
    win_signed,
]
final_entries.sort(key=lambda p: p.name)
(sigs / "SHA256SUMS").write_text("".join(f"{sha256_file(p)}  {p.name}\n" for p in final_entries))

# Use short /tmp dirs for GNUPGHOME so gpg-agent sockets stay well below macOS's 104-byte UNIX_PATH_MAX.
gpg_root = Path(tempfile.mkdtemp(dir="/tmp", prefix="dwg"))
try:
    gpg_home = gpg_root / "m"
    gpg_home.mkdir(mode=0o700)
    env = {**os.environ, "GNUPGHOME": str(gpg_home)}
    subprocess.run(["gpg", "--batch", "--passphrase", "", "--quick-generate-key", "Release E2E <e2e@example.com>", "ed25519", "sign", "never"], check=True, env=env, capture_output=True)
    fpr = subprocess.check_output(["gpg", "--batch", "--with-colons", "--list-secret-keys"], env=env, text=True)
    primary_fpr = [line.split(":")[9] for line in fpr.splitlines() if line.startswith("fpr:")][0]
    (wk / "pgp.fpr").write_text(primary_fpr)
    subprocess.run(["gpg", "--batch", "--armor", "--output", str(wk / "release-key.asc"), "--export", primary_fpr], check=True, env=env, capture_output=True)
    subprocess.run(["gpg", "--batch", "--yes", "--armor", "--detach-sign", "--digest-algo", "SHA256", "--local-user", primary_fpr,
                    "--output", str(sigs / "SHA256SUMS.asc"), str(sigs / "SHA256SUMS")], check=True, env=env, capture_output=True)

    # The stable update manifest (docs/release/STABLE-UPDATES.md), signed before publication with the backup key's
    # primary into sigs/stable/, as the app reads it; variants for release-attach's refusals.
    subprocess.run(["gpg", "--batch", "--passphrase", "", "--quick-generate-key", "Backup E2E <backup@example.com>", "ed25519", "sign", "never"], check=True, env=env, capture_output=True)
    keys = subprocess.check_output(["gpg", "--batch", "--with-colons", "--list-keys", "backup@example.com"], env=env, text=True)
    backup_fpr = [line.split(":")[9] for line in keys.splitlines() if line.startswith("fpr:")][0]
    (wk / "backup.fpr").write_text(backup_fpr)
    subprocess.run(["gpg", "--batch", "--armor", "--output", str(wk / "backup-key.asc"), "--export", backup_fpr], check=True, env=env, capture_output=True)
    import time as _time
    now = int(_time.time())
    def iso(t):
        return _time.strftime("%Y-%m-%dT%H:%M:%SZ", _time.gmtime(t))
    def stable_manifest(v=ver, released=now, expires=now + 366 * 86400):
        base = f"https://github.com/dashpay/dashpay-desktop/releases/download/v{v}/"
        def entry(path, name):
            return {"url": base + name, "sha256": sha256_file(path), "size": path.stat().st_size}
        mac = entry(signed_app_tar, f"dashpay-desktop-{v}-macos-universal.app.tar.gz")
        return {"schema": 1, "product": "dashpay-desktop", "channel": "stable", "version": v,
                "released": iso(released), "expires": iso(expires), "platforms": {
                    "linux-x86_64-appimage": entry(unsigned / f"dashpay-desktop-{ver}-linux-x86_64.AppImage", f"dashpay-desktop-{v}-linux-x86_64.AppImage"),
                    "windows-x86_64-nsis": entry(win_signed, f"dashpay-desktop-{v}-windows-x64-setup.exe"),
                    "darwin-aarch64-app": mac, "darwin-x86_64-app": dict(mac)}}
    def write_stable(d, m, key, sign_env=env, extra=()):
        d.mkdir(parents=True, exist_ok=True)
        (d / "stable-update.json").write_text(json.dumps(m, indent=2) + "\n")
        subprocess.run(["gpg", "--batch", "--yes", "--armor", "--detach-sign", "--digest-algo", "SHA256", *extra, "--local-user", key,
                        "--output", str(d / "stable-update.json.asc"), str(d / "stable-update.json")], check=True, env=sign_env, capture_output=True)
    write_stable(sigs / "stable", stable_manifest(), backup_fpr + "!")
    write_stable(wk / "stable-relkey", stable_manifest(), primary_fpr)
    write_stable(wk / "stable-badver", stable_manifest(v="0.1.1"), backup_fpr + "!")
    m = stable_manifest(); m["platforms"]["linux-x86_64-appimage"]["sha256"] = "0" * 64
    write_stable(wk / "stable-badhash", m, backup_fpr + "!")
    m = stable_manifest(); m["platforms"]["windows-x86_64-nsis"]["size"] += 1
    write_stable(wk / "stable-badsize", m, backup_fpr + "!")
    write_stable(wk / "stable-expired", stable_manifest(released=now - 10 * 86400, expires=now - 86400), backup_fpr + "!")
    write_stable(wk / "stable-future", stable_manifest(released=now + 2 * 3600), backup_fpr + "!")
    m = stable_manifest(); m["notes"] = "x"
    write_stable(wk / "stable-extrakey", m, backup_fpr + "!")
    write_stable(wk / "stable-textmode", stable_manifest(), backup_fpr + "!", extra=("--textmode",))

    # Write valid signing-identities.json for the test
    (wk / "identities.json").write_text(json.dumps({
        "schema": 1,
        "pgp_fingerprint": primary_fpr,
        "pgp_backup_fingerprint": backup_fpr,
        "apple_team_id": "TESTTEAM01",
        "windows_leaf_sha256": win_leaf_sha,
    }, indent=2) + "\n")
    (wk / "identities-signer.json").write_text(json.dumps({
        "schema": 1,
        "pgp_fingerprint": primary_fpr,
        "pgp_backup_fingerprint": backup_fpr,
        "apple_team_id": "TESTTEAM01",
        "windows_leaf_sha256": "sha256:REPLACE_WITH_64_HEX_WINDOWS_LEAF_CERT_SHA256",
        "windows_signer": {"organization": "Dash Core Test Org, Inc.", "eku": "1.3.6.1.4.1.311.97.11.22.33.44"},
    }, indent=2) + "\n")

    # Create a tampered SHA256SUMS (still validly PGP-signed) to verify SHA256SUMS mismatch detection
    bad_sums = (sigs / "SHA256SUMS").read_text().replace(sha256_file(unsigned / f"dashpay-desktop-{ver}-linux-amd64.deb"), "0" * 64)
    (wk / "SHA256SUMS.bad").write_text(bad_sums)
    subprocess.run(["gpg", "--batch", "--yes", "--armor", "--detach-sign", "--digest-algo", "SHA256", "--local-user", primary_fpr,
                    "--output", str(wk / "SHA256SUMS.bad.asc"), str(wk / "SHA256SUMS.bad")], check=True, env=env, capture_output=True)
    subprocess.run(["gpgconf", "--kill", "all"], env=env, capture_output=True)

    # L1: Create a revoked PGP key, sign SHA256SUMS with it, revoke it, and export revoked pubkey
    rev_home = gpg_root / "r"
    rev_home.mkdir(mode=0o700)
    rev_env = {**os.environ, "GNUPGHOME": str(rev_home)}
    subprocess.run(["gpg", "--batch", "--passphrase", "", "--quick-generate-key", "Revoked E2E <rev@example.com>", "ed25519", "sign", "never"], check=True, env=rev_env, capture_output=True)
    rev_out = subprocess.check_output(["gpg", "--batch", "--with-colons", "--list-secret-keys"], env=rev_env, text=True)
    rev_fpr = [line.split(":")[9] for line in rev_out.splitlines() if line.startswith("fpr:")][0]
    (wk / "rev.fpr").write_text(rev_fpr)
    subprocess.run(["gpg", "--batch", "--yes", "--armor", "--detach-sign", "--digest-algo", "SHA256", "--local-user", rev_fpr,
                    "--output", str(wk / "SHA256SUMS.rev.asc"), str(sigs / "SHA256SUMS")], check=True, env=rev_env, capture_output=True)
    rev_cert = rev_home / "openpgp-revocs.d" / f"{rev_fpr}.rev"
    # Strip leading ':' gpg adds before -----BEGIN in auto-generated revoc certs
    rev_text = rev_cert.read_text().replace("\n:-----BEGIN", "\n-----BEGIN")
    if rev_text.startswith(":-----BEGIN"):
        rev_text = rev_text[1:]
    rev_cert.write_text(rev_text)
    subprocess.run(["gpg", "--batch", "--import", str(rev_cert)], check=True, env=rev_env, capture_output=True)
    subprocess.run(["gpg", "--batch", "--armor", "--output", str(wk / "revoked-key.asc"), "--export", rev_fpr], check=True, env=rev_env, capture_output=True)
    subprocess.run(["gpgconf", "--kill", "all"], env=rev_env, capture_output=True)

    # H2: Create an attacker PGP key (simulating a key supplied inside sigs_repo)
    atk_home = gpg_root / "a"
    atk_home.mkdir(mode=0o700)
    atk_env = {**os.environ, "GNUPGHOME": str(atk_home)}
    subprocess.run(["gpg", "--batch", "--passphrase", "", "--quick-generate-key", "Attacker <atk@example.com>", "ed25519", "sign", "never"], check=True, env=atk_env, capture_output=True)
    atk_out = subprocess.check_output(["gpg", "--batch", "--with-colons", "--list-secret-keys"], env=atk_env, text=True)
    atk_fpr = [line.split(":")[9] for line in atk_out.splitlines() if line.startswith("fpr:")][0]
    (wk / "atk.fpr").write_text(atk_fpr)
    write_stable(wk / "stable-atk", stable_manifest(), atk_fpr, sign_env=atk_env)
    subprocess.run(["gpg", "--batch", "--armor", "--output", str(wk / "atk-key.asc"), "--export", atk_fpr], check=True, env=atk_env, capture_output=True)
    subprocess.run(["gpg", "--batch", "--yes", "--armor", "--detach-sign", "--digest-algo", "SHA256", "--local-user", atk_fpr,
                    "--output", str(wk / "SHA256SUMS.atk.asc"), str(sigs / "SHA256SUMS")], check=True, env=atk_env, capture_output=True)
    subprocess.run(["gpgconf", "--kill", "all"], env=atk_env, capture_output=True)

    # Signed release candidate: the same unsigned and signed bytes under 0.1.0-rc.1 names, no updater feed,
    # and SHA256SUMS over the 7 bundles and SBOMs, PGP-signed with the pinned key.
    rcv = "0.1.0-rc.1"
    rc_unsigned = e2e / "rc-unsigned"
    rc_sigs = e2e / "rc-sigs"
    rc_unsigned.mkdir()
    (rc_sigs / "win").mkdir(parents=True)
    rc_name = lambda n: n.replace(f"dashpay-desktop-{ver}-", f"dashpay-desktop-{rcv}-")
    for p in sorted(unsigned.iterdir(), key=lambda x: x.name):
        if p.name != "unsigned.SHA256SUMS":
            shutil.copy2(p, rc_unsigned / rc_name(p.name))
    rc_u_text = "".join(f"{sha256_file(p)}  {p.name}\n" for p in sorted(rc_unsigned.iterdir(), key=lambda x: x.name))
    (rc_unsigned / "unsigned.SHA256SUMS").write_text(rc_u_text)
    (rc_sigs / "unsigned.SHA256SUMS").write_text(rc_u_text)
    shutil.copytree(sigs / "osx", rc_sigs / "osx")
    shutil.copy2(sigs / "win" / f"{win_name}.pem", rc_sigs / "win" / f"{rc_name(win_name)}.pem")
    shutil.copy2(signed_dmg, wk / rc_name(signed_dmg.name))
    rc_final = [(sha256_file(unsigned / f"dashpay-desktop-{ver}-{suf}"), f"dashpay-desktop-{rcv}-{suf}")
                for suf in ("linux-amd64.deb", "linux-x86_64.AppImage", "linux-x86_64.flatpak", "sbom-npm.cdx.json", "sbom-rust.cdx.json")]
    rc_final += [(sha256_file(signed_dmg), rc_name(signed_dmg.name)), (sha256_file(win_signed), rc_name(win_name))]
    (rc_sigs / "SHA256SUMS").write_text("".join(f"{h}  {n}\n" for h, n in sorted(rc_final, key=lambda t: t[1])))
    subprocess.run(["gpg", "--batch", "--yes", "--armor", "--detach-sign", "--digest-algo", "SHA256", "--local-user", primary_fpr,
                    "--output", str(rc_sigs / "SHA256SUMS.asc"), str(rc_sigs / "SHA256SUMS")], check=True, env=env, capture_output=True)
    subprocess.run(["gpgconf", "--kill", "all"], env=env, capture_output=True)

    # release-sign.yml: CI's own PGP key, pinned apart from the release key, signs a candidate's SHA256SUMS
    ci_home = gpg_root / "c"
    ci_home.mkdir(mode=0o700)
    ci_env = {**os.environ, "GNUPGHOME": str(ci_home)}
    subprocess.run(["gpg", "--batch", "--passphrase", "", "--quick-generate-key", "CI candidates <ci@example.com>", "ed25519", "sign", "never"], check=True, env=ci_env, capture_output=True)
    ci_out = subprocess.check_output(["gpg", "--batch", "--with-colons", "--list-secret-keys"], env=ci_env, text=True)
    ci_fpr = [line.split(":")[9] for line in ci_out.splitlines() if line.startswith("fpr:")][0]
    (wk / "ci.fpr").write_text(ci_fpr)
    subprocess.run(["gpg", "--batch", "--armor", "--output", str(wk / "ci-release-key.asc"), "--export", ci_fpr], check=True, env=ci_env, capture_output=True)
    for sums, out in ((rc_sigs / "SHA256SUMS", wk / "SHA256SUMS.rc.ci.asc"), (sigs / "SHA256SUMS", wk / "SHA256SUMS.stable.ci.asc")):
        subprocess.run(["gpg", "--batch", "--yes", "--armor", "--detach-sign", "--digest-algo", "SHA256", "--local-user", ci_fpr,
                        "--output", str(out), str(sums)], check=True, env=ci_env, capture_output=True)
    subprocess.run(["gpgconf", "--kill", "all"], env=ci_env, capture_output=True)
    ids = json.loads((wk / "identities.json").read_text())
    (wk / "identities-ci.json").write_text(json.dumps({**ids, "ci_pgp_fingerprint": ci_fpr}, indent=2) + "\n")
    (wk / "identities-ci-same.json").write_text(json.dumps({**ids, "ci_pgp_fingerprint": primary_fpr.lower()}, indent=2) + "\n")
finally:
    shutil.rmtree(gpg_root, ignore_errors=True)
PY

  e2e_fpr=$(cat "$e2e/work/pgp.fpr")
  e2e_rev_fpr=$(cat "$e2e/work/rev.fpr")
  e2e_atk_fpr=$(cat "$e2e/work/atk.fpr")
  e2e_leaf=$(cat "$e2e/work/win.leaf")
  attach_path=$PATH
  if [[ "$(uname -s)" == Darwin ]]; then
    # On real macOS runners (script-tests-macos), stub only Apple-notarization tools for our
    # synthetic .app/.dmg fixtures while exercising REAL /bin/bash 3.2, Python 3.15, Homebrew
    # osslsigncode, gpg, BSD grep, and release-attach.sh's Darwin code paths.
    mac_bin=$e2e/mac-bin
    mkdir -p "$mac_bin"
    cat > "$mac_bin/codesign" <<'CS'
#!/usr/bin/env bash
case "$*" in
  -d\ --entitlements\ -\ --xml\ *) echo '<plist><dict><key>com.apple.security.device.camera</key><true/></dict></plist>'; exit 0 ;;
  *subject.OU*TESTTEAM01*1.2.840.113635.100.6.1.13*|*1.2.840.113635.100.6.1.13*subject.OU*TESTTEAM01*) exit 0 ;;
  *) echo "stub codesign: missing Developer ID OID + Team ID requirement: $*" >&2; exit 1 ;;
esac
CS
    cat > "$mac_bin/spctl" <<'SP'
#!/usr/bin/env bash
exit 0
SP
    cat > "$mac_bin/xcrun" <<'XC'
#!/usr/bin/env bash
exit 0
XC
    cat > "$mac_bin/hdiutil" <<HD
#!/usr/bin/env bash
if [[ "\$1" == attach ]]; then
  mnt=
  prev=
  for a in "\$@"; do
    [[ "\$prev" == -mountpoint ]] && mnt=\$a
    prev=\$a
  done
  cp -Rp "$e2e/work/signed-app/DashPay Desktop.app" "\$mnt/"
  ln -s /Applications "\$mnt/Applications"
fi
exit 0
HD
    chmod +x "$mac_bin/codesign" "$mac_bin/spctl" "$mac_bin/xcrun" "$mac_bin/hdiutil"
    attach_path="$mac_bin:$PATH"
  fi
  attach_base=(
    --version 0.1.0
    --unsigned-dir "$e2e/unsigned"
    --sigs-dir "$e2e/sigs"
    --signed-dmg "$e2e/work/dashpay-desktop-0.1.0-macos-universal.dmg"
    --identities-file "$e2e/work/identities.json"
    --pgp-pubkey "$e2e/work/release-key.asc"
    --pgp-backup-pubkey "$e2e/work/backup-key.asc"
    --win-ca-file "$e2e/work/win.crt"
    --skip-win-chain-verify
  )
  if [[ "$(uname -s)" != Darwin ]]; then
    attach_base+=(--allow-non-darwin)
  fi

  attach_rc=0
  PATH="$attach_path" "$here/release-attach.sh" "${attach_base[@]}" --out-dir "$e2e/attached" > "$e2e/attach.out" 2>&1 || attach_rc=$?
  check "release-attach: verifies unsigned hashes, attaches Windows+macOS detached sigs, verifies pinned leaf+PGP+SHA256SUMS; 10 files, no latest.json" \
    '[[ $attach_rc -eq 0 && -f "$e2e/attached/signed-manifest.json" ]] && jq -e --arg fpr "$e2e_fpr" --arg leaf "$e2e_leaf" ".pgp_fpr == \$fpr and .apple_team_id == \"TESTTEAM01\" and .windows_leaf_sha256 == \$leaf and (.files | length) == 12 and (.files | has(\"latest.json\") | not) and (.files | has(\"dashpay-desktop-0.1.0-macos-universal.app.tar.gz\")) and (.files | has(\"stable-update.json\")) and (.files | has(\"stable-update.json.asc\"))" "$e2e/attached/signed-manifest.json" >/dev/null && [[ "$(ls "$e2e/attached/feed" | tr "\n" " ")" == "dashpay-desktop-0.1.0-macos-universal.app.tar.gz stable-update.json stable-update.json.asc " ]] && cmp -s "$e2e/sigs/stable/stable-update.json" "$e2e/attached/feed/stable-update.json" && grep -q "verified stable-update.json and its signature" "$e2e/attach.out"'
  if [[ $attach_rc -ne 0 || ! -f "$e2e/attached/signed-manifest.json" ]]; then
    echo "--- release-attach.sh output (rc=$attach_rc) ---" >&2
    cat "$e2e/attach.out" >&2 || true
    echo "--- end release-attach.sh output ---" >&2
  fi

  # Feed release-attach.sh's output directly into release-publish.sh via REAL workflow_dispatch + DW_SIGNED_DISPATCH=1 (Blocker #1)
  fs_reset
  SIGNED_MANIFEST=$e2e/attached/signed-manifest.json FEED=$e2e/attached/feed DIST=$e2e/attached/dist \
    DW_SIGNED_DISPATCH=1 DW_SIGNING_REQUIRED=1 run workflow_dispatch refs/tags/v0.1.0 "$c2" 0.1.0
  check "Blocker #1: release-attach -> release-publish (real workflow_dispatch + DW_SIGNED_DISPATCH=1): creates the release with all 12 verified attested assets, the manifest pair among them" \
    '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 12 ]] && log_has "release create v0.1.0 " && log_has "/attest/SHA256SUMS.asc" && log_has "/attest/dashpay-desktop-0.1.0-macos-universal.app.tar.gz" && log_has "/attest/stable-update.json " && log_has "/attest/stable-update.json.asc" && ! log_has "latest.json" && ! log_has "release upload"'
  if [[ $status -ne 0 ]]; then
    echo "--- release-publish.sh output (status=$status) ---" >&2
    cat "$work/prep.out" "$work/pub.out" >&2 || true
    echo "--- end release-publish.sh output ---" >&2
  fi

  # Real Tauri CLI (@tauri-apps/cli 2.12.1) minisign fixture: known-good, 1-byte-tampered artifact, and tampered trusted comment
  real_ms_pub=$(cat "$e2e/work/tauri-real-fixture/pubkey.b64")
  real_ms_rc=0
  python3 "$here/verify-minisign.py" --pubkey "$real_ms_pub" \
    --latest-json "$e2e/work/tauri-real-fixture/latest.json" --version 0.1.0 \
    --files-dir "$e2e/work/tauri-real-fixture" --repo o/r > "$e2e/real-ms-ok.out" 2>&1 || real_ms_rc=$?
  check "verify-minisign: accepts real Tauri CLI (@tauri-apps/cli 2.12.1) signed 4-platform fixture" \
    '[[ $real_ms_rc -eq 0 ]] && grep -q "3DD113007F5F85BE" "$e2e/real-ms-ok.out"'

  cp -R "$e2e/work/tauri-real-fixture" "$e2e/work/tauri-real-tampered"
  python3 - "$e2e/work/tauri-real-tampered/dashpay-desktop-0.1.0-linux-x86_64.AppImage" <<'PY'
import sys
from pathlib import Path
p = Path(sys.argv[1]); b = bytearray(p.read_bytes()); b[0] ^= 0x01; p.write_bytes(bytes(b))
PY
  real_ms_bad_rc=0
  python3 "$here/verify-minisign.py" --pubkey "$real_ms_pub" \
    --latest-json "$e2e/work/tauri-real-tampered/latest.json" --version 0.1.0 \
    --files-dir "$e2e/work/tauri-real-tampered" --repo o/r > "$e2e/real-ms-bad.out" 2>&1 || real_ms_bad_rc=$?
  check "verify-minisign: rejects real Tauri CLI fixture after flipping 1 byte of the artifact" \
    '[[ $real_ms_bad_rc -ne 0 ]] && grep -q "artifact signature verification failed" "$e2e/real-ms-bad.out"'

  real_ms_tc_rc=0
  python3 "$here/verify-minisign.py" --pubkey "$real_ms_pub" \
    --latest-json "$e2e/work/tauri-real-fixture/latest-badtc.json" --version 0.1.0 \
    --files-dir "$e2e/work/tauri-real-fixture" --repo o/r > "$e2e/real-ms-tc.out" 2>&1 || real_ms_tc_rc=$?
  check "verify-minisign: rejects real Tauri CLI fixture when trusted comment is modified" \
    '[[ $real_ms_tc_rc -ne 0 ]] && grep -q "global signature over trusted comment failed" "$e2e/real-ms-tc.out"'

  # Windows CA bundle detection: test comment-only placeholder fixture AND populated real (test) CA bundle fixture,
  # plus adaptive validation of production docs/release/windows-ca.pem so committing the real CA bundle keeps tests green.
  check "Blocker #4: comment-only placeholder Windows CA fixture does not match standalone BEGIN CERTIFICATE delimiter" \
    '! grep -qx -- "-----BEGIN CERTIFICATE-----" "$e2e/work/windows-ca-placeholder.pem"'
  check "Windows CA bundle: populated test CA fixture matches standalone BEGIN CERTIFICATE delimiter" \
    'grep -qx -- "-----BEGIN CERTIFICATE-----" "$e2e/work/windows-ca-populated.pem"'
  pop_ca_rc=0
  PATH="$attach_path" "$here/release-attach.sh" "${attach_base[@]}" \
    --win-ca-file "$e2e/work/windows-ca-populated.pem" --out-dir "$e2e/attached-popca" > "$e2e/attach-popca.out" 2>&1 || pop_ca_rc=$?
  check "Windows CA bundle: release-attach succeeds with populated test CA bundle (comment header + PEM cert)" \
    '[[ $pop_ca_rc -eq 0 && -f "$e2e/attached-popca/signed-manifest.json" ]]'
  if grep -qx -- "-----BEGIN CERTIFICATE-----" "$here/../../docs/release/windows-ca.pem"; then
    check "Windows CA bundle: populated production docs/release/windows-ca.pem parses as a valid X.509 PEM certificate" \
      'grep -qx -- "-----END CERTIFICATE-----" "$here/../../docs/release/windows-ca.pem" && openssl x509 -noout -in "$here/../../docs/release/windows-ca.pem" >/dev/null 2>&1'
  else
    check "Windows CA bundle: unpopulated production docs/release/windows-ca.pem is skipped by workflow standalone delimiter check" \
      '! grep -qx -- "-----BEGIN CERTIFICATE-----" "$here/../../docs/release/windows-ca.pem"'
  fi

  # Helper for negative release-attach.sh checks
  expect_attach_fail() {
    local label=$1 pattern=$2 log=$3; shift 3
    local rc=0
    PATH="$attach_path" "$here/release-attach.sh" "$@" > "$log" 2>&1 || rc=$?
    check "$label" "[[ $rc -ne 0 ]] && grep -qE \"$pattern\" \"$log\""
    if [[ $rc -eq 0 ]] || ! grep -qE "$pattern" "$log"; then
      echo "--- $label (rc=$rc) ---" >&2
      cat "$log" >&2 || true
    fi
  }

  expect_attach_fail \
    "Blocker #4: release-attach refuses comment-only placeholder Windows CA fixture when passed as --win-ca-file" \
    "no valid PEM certificate" "$e2e/attach-badca.out" \
    "${attach_base[@]}" --win-ca-file "$e2e/work/windows-ca-placeholder.pem" --out-dir "$e2e/attached-badca"

  # The retired keys stay refused wherever verify-minisign.py checks a key (the candidate feed).
  for case_spec in \
    "tauri-retired:refusing retired updater key .*ED322B963B527B21:Blocker #6: verify-minisign refuses retired CI updater key ED322B963B527B21" \
    "tauri-relabelled-retired:refusing retired updater key .*7821a52f7420d388:verify-minisign refuses retired CI Ed25519 pubkey bytes even when relabelled with a new key ID" \
    "tauri-torsion-retired:non-prime-order:L2: verify-minisign refuses torsion-shifted retired CI Ed25519 pubkey (A' = A + T8)"; do
    IFS=: read -r cconf cpat clabel <<<"$case_spec"
    vm_rc=0
    python3 -I "$here/verify-minisign.py" --check-key-only --pubkey "$(jq -r .plugins.updater.pubkey "$e2e/work/$cconf.conf.json")" \
      > "$e2e/$cconf.out" 2>&1 || vm_rc=$?
    check "$clabel" '[[ $vm_rc -ne 0 ]] && grep -qE "$cpat" "$e2e/$cconf.out"'
  done

  norepo_rc=0
  python3 "$here/verify-minisign.py" --pubkey "$real_ms_pub" \
    --latest-json "$e2e/work/tauri-real-fixture/latest.json" --version 0.1.0 \
    --files-dir "$e2e/work/tauri-real-fixture" > "$e2e/real-ms-norepo.out" 2>&1 || norepo_rc=$?
  check "N3: verify-minisign requires --repo when verifying latest.json" \
    '[[ $norepo_rc -ne 0 ]] && grep -q -- "--repo" "$e2e/real-ms-norepo.out"'

  # Unsigned input tampering
  cp -R "$e2e/unsigned" "$e2e/unsigned-bad"
  echo "mutated" >> "$e2e/unsigned-bad/dashpay-desktop-0.1.0-linux-amd64.deb"
  expect_attach_fail \
    "release-attach: refuses to attach signatures when unsigned CI build does not match unsigned.SHA256SUMS" \
    "FAILED|unsigned\.SHA256SUMS" "$e2e/attach-bad.out" \
    "${attach_base[@]}" --unsigned-dir "$e2e/unsigned-bad" --out-dir "$e2e/attached-bad"

  # Wrong PGP fingerprint
  expect_attach_fail \
    "release-attach: refuses SHA256SUMS.asc signed by a non-matching PGP primary fingerprint" \
    "expected 0000000000000000000000000000000000000000" "$e2e/attach-bad-pgp.out" \
    "${attach_base[@]}" --pgp-fingerprint 0000000000000000000000000000000000000000 --out-dir "$e2e/attached-bad-pgp"

  # N4: Off Darwin, release-attach.sh fails closed unless --allow-non-darwin is explicitly passed
  if [[ "$(uname -s)" != Darwin ]]; then
    expect_attach_fail \
      "N4: release-attach refuses non-Darwin host unless --allow-non-darwin is given" \
      "require macOS|--allow-non-darwin" "$e2e/attach-nondarwin.out" \
      --version 0.1.0 --unsigned-dir "$e2e/unsigned" --sigs-dir "$e2e/sigs" \
      --out-dir "$e2e/attached-nondarwin" --signed-dmg "$e2e/work/dashpay-desktop-0.1.0-macos-universal.dmg" \
      --identities-file "$e2e/work/identities.json" --pgp-pubkey "$e2e/work/release-key.asc" \
      --win-ca-file "$e2e/work/win.crt" --skip-win-chain-verify
  fi

  # N5: Dropping a line from sigs/unsigned.SHA256SUMS (would pass sha256sum -c alone) is refused by byte-for-byte cmp
  cp -R "$e2e/sigs" "$e2e/sigs-trunc-unsigned"
  head -n 2 "$e2e/sigs/unsigned.SHA256SUMS" > "$e2e/sigs-trunc-unsigned/unsigned.SHA256SUMS"
  expect_attach_fail \
    "N5: release-attach refuses sigs/unsigned.SHA256SUMS that differs byte-for-byte from CI's unsigned.SHA256SUMS" \
    "differs from CI" "$e2e/attach-trunc-unsigned.out" \
    "${attach_base[@]}" --sigs-dir "$e2e/sigs-trunc-unsigned" --out-dir "$e2e/attached-trunc-unsigned"

  # H2 / Decision 5 / r4687084401: test-owned placeholder signing-identities.json fails closed (independent of production repo file),
  # and validate production docs/release/signing-identities.json adaptively whether placeholder or populated.
  expect_attach_fail \
    "H2/Decision 5: release-attach fails closed on placeholder signing-identities.json fixture (no fingerprint)" \
    "pinned PGP primary fingerprint" "$e2e/attach-nofpr.out" \
    --version 0.1.0 --unsigned-dir "$e2e/unsigned" --sigs-dir "$e2e/sigs" \
    --identities-file "$e2e/work/identities-placeholder.json" \
    --out-dir "$e2e/attached-nofpr" --signed-dmg "$e2e/work/dashpay-desktop-0.1.0-macos-universal.dmg" \
    --allow-non-darwin
  ids_ok='.schema == 1 and ((.pgp_fingerprint | startswith("REPLACE_")) or (.pgp_fingerprint | test("^[0-9a-fA-F]{40}$"))) and ((.apple_team_id | startswith("REPLACE_")) or (.apple_team_id | test("^[A-Z0-9]{10}$"))) and (if has("windows_signer") then ((.windows_leaf_sha256 // "REPLACE_") | contains("REPLACE_")) and (.windows_signer | (.organization | type == "string" and length > 0) and (.eku | test("^1[.]3[.]6[.]1[.]4[.]1[.]311[.]97[.][0-9]+[.][0-9]+[.][0-9]+[.][0-9]+$"))) else ((.windows_leaf_sha256 | contains("REPLACE_")) or (.windows_leaf_sha256 | test("^sha256:[0-9a-fA-F]{64}$"))) end) and ((.ci_pgp_fingerprint // "REPLACE_") | (startswith("REPLACE_") or test("^[0-9a-fA-F]{40}$"))) and (((.ci_pgp_fingerprint // "") | ascii_upcase) != (.pgp_fingerprint | ascii_upcase)) and ((.pgp_backup_fingerprint // "REPLACE_") | (startswith("REPLACE_") or test("^[0-9a-fA-F]{40}$"))) and (((.pgp_backup_fingerprint // "-") | ascii_upcase) as $b | ($b != (.pgp_fingerprint | ascii_upcase) and $b != ((.ci_pgp_fingerprint // "") | ascii_upcase)))'
  check "signing-identities.json: production repo file is valid schema 1 (placeholder or properly formatted real identities)" \
    'jq -e "$ids_ok" "$here/../../docs/release/signing-identities.json" >/dev/null'
  check "signing-identities.json: the shape check takes a windows_signer pin without a leaf hash, and refuses both together" \
    'jq -e "$ids_ok" "$e2e/work/identities-signer.json" >/dev/null && jq "del(.windows_leaf_sha256)" "$e2e/work/identities-signer.json" | jq -e "$ids_ok" >/dev/null && ! jq --arg leaf "$e2e_leaf" ".windows_leaf_sha256 = \$leaf" "$e2e/work/identities-signer.json" | jq -e "$ids_ok" >/dev/null 2>&1'

  # H2: missing SHA256SUMS.asc at attach time
  cp -R "$e2e/sigs" "$e2e/sigs-noasc"
  rm -f "$e2e/sigs-noasc/SHA256SUMS.asc"
  expect_attach_fail \
    "H2: release-attach refuses missing SHA256SUMS.asc" \
    "missing .*SHA256SUMS\.asc" "$e2e/attach-noasc.out" \
    "${attach_base[@]}" --sigs-dir "$e2e/sigs-noasc" --out-dir "$e2e/attached-noasc"

  # H2: SHA256SUMS.asc signed by attacker key supplied inside sigs repo is refused (both path check and key check)
  cp -R "$e2e/sigs" "$e2e/sigs-atk"
  cp "$e2e/work/atk-key.asc" "$e2e/sigs-atk/release-key.asc"
  cp "$e2e/work/SHA256SUMS.atk.asc" "$e2e/sigs-atk/SHA256SUMS.asc"
  expect_attach_fail \
    "H2: release-attach refuses PGP public key loaded from inside --sigs-dir" \
    "refusing PGP public key loaded from inside --sigs-dir" "$e2e/attach-atk-path.out" \
    "${attach_base[@]}" --sigs-dir "$e2e/sigs-atk" --pgp-pubkey "$e2e/sigs-atk/release-key.asc" \
    --pgp-fingerprint "$e2e_atk_fpr" --out-dir "$e2e/attached-atk-path"
  expect_attach_fail \
    "H2: release-attach refuses SHA256SUMS.asc signed by attacker key when pinned to repo key" \
    "gpg --verify failed|expected" "$e2e/attach-atk-key.out" \
    "${attach_base[@]}" --sigs-dir "$e2e/sigs-atk" --out-dir "$e2e/attached-atk-key"

  # L1: revoked PGP key is refused even though gpg exits 0 with VALIDSIG
  cp -R "$e2e/sigs" "$e2e/sigs-rev"
  cp "$e2e/work/SHA256SUMS.rev.asc" "$e2e/sigs-rev/SHA256SUMS.asc"
  expect_attach_fail \
    "L1: release-attach refuses SHA256SUMS.asc signed by a revoked PGP key" \
    "revoked, expired, or bad" "$e2e/attach-rev.out" \
    "${attach_base[@]}" --sigs-dir "$e2e/sigs-rev" --pgp-pubkey "$e2e/work/revoked-key.asc" \
    --pgp-fingerprint "$e2e_rev_fpr" --out-dir "$e2e/attached-rev"

  # H1: symlink inside sigs dir refused by release-attach.sh AND macos-detached-sig.py apply
  cp -R "$e2e/sigs" "$e2e/sigs-sym"
  ln -s /etc/hosts "$e2e/sigs-sym/osx/DashPay Desktop.app/Contents/evil-link"
  expect_attach_fail \
    "H1: release-attach refuses sigs directory containing symlinks" \
    "refusing sigs directory containing symlinks" "$e2e/attach-sym.out" \
    "${attach_base[@]}" --sigs-dir "$e2e/sigs-sym" --out-dir "$e2e/attached-sym"

  sym_py_rc=0
  python3 "$here/macos-detached-sig.py" apply "$e2e/work/unsigned-app/DashPay Desktop.app" \
    "$e2e/sigs-sym/osx/DashPay Desktop.app" "$e2e/work/out-sym.app" > "$e2e/sym-py.out" 2>&1 || sym_py_rc=$?
  check "H1: macos-detached-sig.py apply refuses symlinks in sigs directory" \
    '[[ $sym_py_rc -ne 0 ]] && grep -qF "refusing symlink" "$e2e/sym-py.out"'

  # H1: path traversal in bundle_sig_files[].path AND L2 untrusted cs_file refused by macos-detached-sig.py apply
  cp -R "$e2e/sigs/osx/DashPay Desktop.app" "$e2e/work/sigs-trav"
  jq '.bundle_sig_files[0].path = "Contents/L/../../escaped-victim.py"' "$e2e/sigs/osx/DashPay Desktop.app/manifest.json" > "$e2e/work/sigs-trav/manifest.json"
  trav_rc=0
  python3 "$here/macos-detached-sig.py" apply "$e2e/work/unsigned-app/DashPay Desktop.app" \
    "$e2e/work/sigs-trav" "$e2e/work/out-trav.app" > "$e2e/trav.out" 2>&1 || trav_rc=$?
  check "H1: macos-detached-sig.py apply refuses bundle_sig_files path traversal outside allowlist" \
    '[[ $trav_rc -ne 0 && ! -e "$e2e/work/escaped-victim.py" ]] && grep -qF "outside allowlist" "$e2e/trav.out"'

  cp -R "$e2e/sigs/osx/DashPay Desktop.app" "$e2e/work/sigs-cs"
  jq '.macho_binaries[0].slices[0].cs_file = "../evil.cs"' "$e2e/sigs/osx/DashPay Desktop.app/manifest.json" > "$e2e/work/sigs-cs/manifest.json"
  cs_rc=0
  python3 "$here/macos-detached-sig.py" apply "$e2e/work/unsigned-app/DashPay Desktop.app" \
    "$e2e/work/sigs-cs" "$e2e/work/out-cs.app" > "$e2e/cs.out" 2>&1 || cs_rc=$?
  check "H1/L2: macos-detached-sig.py apply refuses non-canonical cs_file path" \
    '[[ $cs_rc -ne 0 ]] && grep -qF "Untrusted cs_file" "$e2e/cs.out"'

  # r4687084381: failed extract preserves previously valid sigs_dir intact (staged rename-aside swap)
  cp -R "$e2e/sigs/osx/DashPay Desktop.app" "$e2e/work/sigs-preserve"
  printf 'keep-prior-sigs\n' > "$e2e/work/sigs-preserve/SENTINEL"
  ext_fail_rc=0
  python3 "$here/macos-detached-sig.py" extract "$e2e/work/unsigned-app/DashPay Desktop.app" \
    "$e2e/work/tampered-app/DashPay Desktop.app" "$e2e/work/sigs-preserve" > "$e2e/ext-preserve.out" 2>&1 || ext_fail_rc=$?
  check "r4687084381: failed macos-detached-sig.py extract preserves previous sigs_dir intact" \
    '[[ $ext_fail_rc -ne 0 && "$(cat "$e2e/work/sigs-preserve/SENTINEL")" == "keep-prior-sigs" ]]'

  # r4687084393: apply refuses overlapping out_app (same as or inside unsigned_app) and preserves prior out_app on error
  cp -R "$e2e/work/unsigned-app/DashPay Desktop.app" "$e2e/work/overlap-app.app"
  ov_rc=0
  python3 "$here/macos-detached-sig.py" apply "$e2e/work/overlap-app.app" \
    "$e2e/sigs/osx/DashPay Desktop.app" "$e2e/work/overlap-app.app" > "$e2e/ov.out" 2>&1 || ov_rc=$?
  check "r4687084393: macos-detached-sig.py apply refuses out_app overlapping unsigned_app without deleting input" \
    '[[ $ov_rc -ne 0 && -f "$e2e/work/overlap-app.app/Contents/MacOS/dashpay-desktop" ]] && grep -q "overlapping" "$e2e/ov.out"'
  ov_in_rc=0
  python3 "$here/macos-detached-sig.py" apply "$e2e/work/overlap-app.app" \
    "$e2e/sigs/osx/DashPay Desktop.app" "$e2e/work/overlap-app.app/sub.app" > "$e2e/ov-in.out" 2>&1 || ov_in_rc=$?
  check "r4687084393: macos-detached-sig.py apply refuses out_app nested inside unsigned_app" \
    '[[ $ov_in_rc -ne 0 ]] && grep -q "overlapping" "$e2e/ov-in.out"'
  mkdir -p "$e2e/work/prior-out.app"
  printf 'keep-prior-app\n' > "$e2e/work/prior-out.app/SENTINEL"
  app_fail_rc=0
  python3 "$here/macos-detached-sig.py" apply "$e2e/work/unsigned-app/DashPay Desktop.app" \
    "$e2e/work/sigs-cs" "$e2e/work/prior-out.app" > "$e2e/app-preserve.out" 2>&1 || app_fail_rc=$?
  check "r4687084393: failed macos-detached-sig.py apply preserves prior out_app intact" \
    '[[ $app_fail_rc -ne 0 && "$(cat "$e2e/work/prior-out.app/SENTINEL")" == "keep-prior-app" ]]'

  # r4687262777: post-commit backup cleanup failure emits a stderr warning naming the backup path, exits 0, and leaves the new output intact
  mkdir -p "$e2e/work/ro-cleanup/prior.app/locked"
  printf 'locked-old\n' > "$e2e/work/ro-cleanup/prior.app/locked/old.txt"
  chmod 555 "$e2e/work/ro-cleanup/prior.app/locked"
  ro_rc=0
  if [[ $(id -u) -ne 0 ]]; then
    python3 "$here/macos-detached-sig.py" apply "$e2e/work/unsigned-app/DashPay Desktop.app" \
      "$e2e/sigs/osx/DashPay Desktop.app" "$e2e/work/ro-cleanup/prior.app" > "$e2e/ro-cleanup.stdout" 2> "$e2e/ro-cleanup.stderr" || ro_rc=$?
  else
    python3 - "$here/macos-detached-sig.py" "$e2e/work/unsigned-app/DashPay Desktop.app" \
      "$e2e/sigs/osx/DashPay Desktop.app" "$e2e/work/ro-cleanup/prior.app" > "$e2e/ro-cleanup.stdout" 2> "$e2e/ro-cleanup.stderr" <<'PY' || ro_rc=$?
import importlib.util, shutil, sys
from pathlib import Path
spec = importlib.util.spec_from_file_location("mds", sys.argv[1])
mds = importlib.util.module_from_spec(spec); spec.loader.exec_module(mds)
orig_rmtree = shutil.rmtree
def fail_backup_rmtree(p, *a, **kw):
    if ".tmp-backup-" in str(p):
        raise PermissionError(13, "Permission denied", str(p))
    return orig_rmtree(p, *a, **kw)
shutil.rmtree = fail_backup_rmtree
sys.argv = [sys.argv[1], "apply", sys.argv[2], sys.argv[3], sys.argv[4]]
mds.main()
PY
  fi
  ro_verify_rc=0
  python3 "$here/macos-detached-sig.py" verify-signed "$e2e/work/ro-cleanup/prior.app" >/dev/null 2>&1 || ro_verify_rc=$?
  check "r4687262777: post-commit backup cleanup failure warns on stderr with backup path, exits 0, and leaves new output intact" \
    '[[ $ro_rc -eq 0 && $ro_verify_rc -eq 0 ]] && grep -q "warning:" "$e2e/ro-cleanup.stderr" && grep -q "\.tmp-backup-" "$e2e/ro-cleanup.stderr"'
  chmod -R u+w "$e2e/work/ro-cleanup" 2>/dev/null || true

  # r4688012535: extract and apply refuse an existing regular file or symlink at the output path, leaving original bytes intact
  printf 'do-not-overwrite-me\n' > "$e2e/work/precious-file.txt"
  ln -s "$e2e/work/precious-file.txt" "$e2e/work/precious-link"
  ext_file_rc=0
  python3 "$here/macos-detached-sig.py" extract "$e2e/work/unsigned-app/DashPay Desktop.app" \
    "$e2e/work/signed-app/DashPay Desktop.app" "$e2e/work/precious-file.txt" > "$e2e/ext-file.out" 2>&1 || ext_file_rc=$?
  check "r4688012535: macos-detached-sig.py extract refuses existing regular file at sigs_dir and preserves its bytes" \
    '[[ $ext_file_rc -ne 0 && "$(cat "$e2e/work/precious-file.txt")" == "do-not-overwrite-me" ]] && grep -q "non-directory" "$e2e/ext-file.out"'
  app_file_rc=0
  python3 "$here/macos-detached-sig.py" apply "$e2e/work/unsigned-app/DashPay Desktop.app" \
    "$e2e/sigs/osx/DashPay Desktop.app" "$e2e/work/precious-file.txt" > "$e2e/app-file.out" 2>&1 || app_file_rc=$?
  check "r4688012535: macos-detached-sig.py apply refuses existing regular file at out_app and preserves its bytes" \
    '[[ $app_file_rc -ne 0 && "$(cat "$e2e/work/precious-file.txt")" == "do-not-overwrite-me" ]] && grep -q "non-directory" "$e2e/app-file.out"'
  app_sym_rc=0
  python3 "$here/macos-detached-sig.py" apply "$e2e/work/unsigned-app/DashPay Desktop.app" \
    "$e2e/sigs/osx/DashPay Desktop.app" "$e2e/work/precious-link" > "$e2e/app-sym.out" 2>&1 || app_sym_rc=$?
  check "r4688012535: macos-detached-sig.py apply refuses symlink at out_app and preserves target bytes" \
    '[[ $app_sym_rc -ne 0 && -L "$e2e/work/precious-link" && "$(cat "$e2e/work/precious-file.txt")" == "do-not-overwrite-me" ]] && grep -q "symlink" "$e2e/app-sym.out"'

  # H2/M4: verify-dmg-layout accepts exact {DashPay Desktop.app, Applications -> /Applications} and refuses extras/mode tamper
  mkdir -p "$e2e/work/dmg-ok"
  cp -R "$e2e/work/signed-app/DashPay Desktop.app" "$e2e/work/dmg-ok/"
  ln -s /Applications "$e2e/work/dmg-ok/Applications"
  dmg_ok_rc=0
  python3 "$here/macos-detached-sig.py" verify-dmg-layout "$e2e/work/dmg-ok" "$e2e/work/signed-app/DashPay Desktop.app" > "$e2e/dmg-ok.out" 2>&1 || dmg_ok_rc=$?
  check "H2/M4: verify-dmg-layout accepts exact {DashPay Desktop.app, Applications -> /Applications}" \
    '[[ $dmg_ok_rc -eq 0 ]]'
  touch "$e2e/work/dmg-ok/evil.command"
  dmg_extra_rc=0
  python3 "$here/macos-detached-sig.py" verify-dmg-layout "$e2e/work/dmg-ok" "$e2e/work/signed-app/DashPay Desktop.app" > "$e2e/dmg-extra.out" 2>&1 || dmg_extra_rc=$?
  check "H2: verify-dmg-layout refuses extra top-level file in .dmg" \
    '[[ $dmg_extra_rc -ne 0 ]] && grep -qF "evil.command" "$e2e/dmg-extra.out"'
  rm -f "$e2e/work/dmg-ok/evil.command" "$e2e/work/dmg-ok/Applications"
  ln -s /tmp "$e2e/work/dmg-ok/Applications"
  dmg_link_rc=0
  python3 "$here/macos-detached-sig.py" verify-dmg-layout "$e2e/work/dmg-ok" "$e2e/work/signed-app/DashPay Desktop.app" > "$e2e/dmg-link.out" 2>&1 || dmg_link_rc=$?
  check "H2: verify-dmg-layout refuses Applications symlink not pointing to /Applications" \
    '[[ $dmg_link_rc -ne 0 ]] && grep -qF "/Applications" "$e2e/dmg-link.out"'

  # M4: wrong Windows leaf hash AND Windows .pem taken from a different executable
  expect_attach_fail \
    "M4: release-attach refuses Windows binary whose leaf cert does not match pinned windows_leaf_sha256" \
    "Failed|leaf|hash|mismatch" "$e2e/attach-badleaf.out" \
    "${attach_base[@]}" --win-leaf-hash "sha256:0000000000000000000000000000000000000000000000000000000000000000" --out-dir "$e2e/attached-badleaf"

  cp -R "$e2e/sigs" "$e2e/sigs-otherwin"
  cp "$e2e/work/other.exe.pem" "$e2e/sigs-otherwin/win/dashpay-desktop-0.1.0-windows-x64-setup.exe.pem"
  expect_attach_fail \
    "M4: release-attach refuses Windows .pem detached signature taken from another executable" \
    "Failed|mismatch|digest|invalid" "$e2e/attach-otherwin.out" \
    "${attach_base[@]}" --sigs-dir "$e2e/sigs-otherwin" --out-dir "$e2e/attached-otherwin"

  # windows_signer: a signer whose leaf certificate changes daily (Azure Artifact Signing) is pinned by its
  # organization and its own EKU, under a pinned root
  signer_ids=(--identities-file "$e2e/work/identities-signer.json")
  signer_rc=0
  PATH="$attach_path" "$here/release-attach.sh" "${attach_base[@]}" "${signer_ids[@]}" --out-dir "$e2e/attached-signer" > "$e2e/attach-signer.out" 2>&1 || signer_rc=$?
  check "windows_signer: release-attach accepts the signer with the pinned organization and EKU, and records it with the leaf it used" \
    '[[ $signer_rc -eq 0 ]] && jq -e --arg leaf "$e2e_leaf" ".windows_leaf_sha256 == \$leaf and .windows_signer == {organization: \"Dash Core Test Org, Inc.\", eku: \"1.3.6.1.4.1.311.97.11.22.33.44\"}" "$e2e/attached-signer/signed-manifest.json" >/dev/null && cmp -s "$e2e/attached/dist/dashpay-desktop-0.1.0-windows-x64-setup.exe" "$e2e/attached-signer/dist/dashpay-desktop-0.1.0-windows-x64-setup.exe"'
  if [[ $signer_rc -ne 0 ]]; then cat "$e2e/attach-signer.out" >&2 || true; fi
  check "windows_signer: a manifest of the leaf-hash pin carries no windows_signer" \
    'jq -e "has(\"windows_signer\") | not" "$e2e/attached/signed-manifest.json" >/dev/null'
  expect_attach_fail \
    "windows_signer: release-attach refuses a signer without the pinned EKU" \
    "no certificate in .* matches the pinned windows_signer" "$e2e/attach-signer-eku.out" \
    "${attach_base[@]}" "${signer_ids[@]}" --win-signer-eku 1.3.6.1.4.1.311.97.11.22.33.45 --out-dir "$e2e/attached-signer-eku"
  expect_attach_fail \
    "windows_signer: release-attach refuses a signer of another organization" \
    "no certificate in .* matches the pinned windows_signer" "$e2e/attach-signer-org.out" \
    "${attach_base[@]}" "${signer_ids[@]}" --win-signer-org "Dash Core Test Org" --out-dir "$e2e/attached-signer-org"
  expect_attach_fail \
    "windows_signer: release-attach refuses a leaf hash and a signer pinned together" \
    "not both" "$e2e/attach-signer-both.out" \
    "${attach_base[@]}" --win-signer-org "Dash Core Test Org, Inc." --win-signer-eku 1.3.6.1.4.1.311.97.11.22.33.44 --out-dir "$e2e/attached-signer-both"
  expect_attach_fail \
    "windows_signer: release-attach refuses a windows_signer whose EKU is a placeholder" \
    "windows_signer.eku must be the identity's own EKU" "$e2e/attach-signer-placeholder.out" \
    "${attach_base[@]}" "${signer_ids[@]}" --win-signer-eku REPLACE_WITH_EKU --out-dir "$e2e/attached-signer-placeholder"
  # the fixture certificate carries both of these, so only the pin's own check refuses them
  for shared_eku in 1.3.6.1.4.1.311.97.1.0 1.3.6.1.5.5.7.3.3; do
    expect_attach_fail \
      "windows_signer: release-attach refuses the EKU $shared_eku, which other signers carry too" \
      "windows_signer.eku must be the identity's own EKU" "$e2e/attach-signer-shared.out" \
      "${attach_base[@]}" "${signer_ids[@]}" --win-signer-eku "$shared_eku" --out-dir "$e2e/attached-signer-shared"
  done
  cp -R "$e2e/sigs" "$e2e/sigs-impostor"
  cp "$e2e/work/impostor.exe.pem" "$e2e/sigs-impostor/win/dashpay-desktop-0.1.0-windows-x64-setup.exe.pem"
  impostor_leaf=$(python3 "$here/windows-signer-leaf.py" "$e2e/work/impostor.exe.pem" "Dash Core Test Org, Inc." 1.3.6.1.4.1.311.97.11.22.33.44 2>/dev/null || true)
  check "windows_signer: an impostor's certificate carries the pinned organization and EKU (the case the next check refuses)" \
    '[[ "$impostor_leaf" =~ ^sha256:[0-9a-f]{64}$ && "$impostor_leaf" != "$e2e_leaf" ]]'
  expect_attach_fail \
    "windows_signer: release-attach refuses a signer with the pinned organization and EKU that no pinned root issued" \
    "self[- ]signed|unable to get local issuer" "$e2e/attach-signer-impostor.out" \
    "${attach_base[@]}" "${signer_ids[@]}" --sigs-dir "$e2e/sigs-impostor" --out-dir "$e2e/attached-signer-impostor"
  # The fixture signature has no timestamp and its certificate is current: osslsigncode accepts that, and a
  # leaf that lives three days would then take the installer's signature with it.
  signer_prod=()
  for a in "${attach_base[@]}"; do
    [[ "$a" == --skip-win-chain-verify ]] || signer_prod+=("$a")
  done
  expect_attach_fail \
    "windows_signer: without the test-only skip flag, release-attach refuses a matching, currently valid signature that carries no timestamp" \
    "no verified timestamp" "$e2e/attach-signer-nots.out" \
    "${signer_prod[@]}" "${signer_ids[@]}" --out-dir "$e2e/attached-signer-nots"
  check "windows_signer: osslsigncode itself accepted that signature, so the timestamp check is what refused it" \
    'grep -qx "Timestamp is not available" "$e2e/attach-signer-nots.out" && grep -qx "Signature verification: ok" "$e2e/attach-signer-nots.out" && [[ ! -e "$e2e/attached-signer-nots/signed-manifest.json" ]]'
  wv_exe="$e2e/attached/dist/dashpay-desktop-0.1.0-windows-x64-setup.exe"
  wv() { # wv <args>: windows-verify-pinned.sh on the attached installer; sets $wv_rc, output in $e2e/wv.out
    wv_rc=0
    "$here/windows-verify-pinned.sh" --exe "$wv_exe" "$@" > "$e2e/wv.out" 2>&1 || wv_rc=$?
  }
  wv --leaf-hash "$e2e_leaf" --ca-file "$e2e/work/win.crt" --skip-chain-verify
  check "windows-verify-pinned: accepts the installer under its leaf-hash pin" \
    '[[ $wv_rc -eq 0 ]] && grep -q "is signed by the pinned signer (leaf $e2e_leaf)" "$e2e/wv.out"'
  wv --signer-org "Dash Core Test Org, Inc." --signer-eku 1.3.6.1.4.1.311.97.11.22.33.44 --ca-file "$e2e/work/win.crt" --skip-chain-verify
  check "windows-verify-pinned: accepts the installer under its organization and EKU pin, reading the leaf from the installer" \
    '[[ $wv_rc -eq 0 ]] && grep -q "is signed by the pinned signer (leaf $e2e_leaf)" "$e2e/wv.out"'
  wv --signer-org "Dash Core Test Org, Inc." --signer-eku 1.3.6.1.4.1.311.97.11.22.33.44 --ca-file "$e2e/work/win.crt"
  check "windows-verify-pinned: refuses that installer for want of a timestamp once the skip flag is gone" \
    '[[ $wv_rc -ne 0 ]] && grep -q "no verified timestamp" "$e2e/wv.out"'
  wv_org=(--signer-org "Dash Core Test Org, Inc." --signer-eku 1.3.6.1.4.1.311.97.11.22.33.44)
  wv_exe="$e2e/work/tsa-signed.exe"
  wv "${wv_org[@]}" --ca-file "$e2e/work/win-and-tsa.pem"
  check "windows-verify-pinned: accepts a signature whose timestamp verifies under the pinned roots, with no skip flag" \
    '[[ $wv_rc -eq 0 ]] && grep -qx "Timestamp Server Signature verification: ok" "$e2e/wv.out" && grep -q "is signed by the pinned signer (leaf $e2e_leaf)" "$e2e/wv.out"'
  if [[ $wv_rc -ne 0 ]]; then cat "$e2e/wv.out" >&2 || true; fi
  wv_exe="$e2e/work/tsa-other-signed.exe"
  wv "${wv_org[@]}" --ca-file "$e2e/work/win-and-tsa.pem"
  check "windows-verify-pinned: refuses a signature whose timestamp is from an authority outside the pinned roots" \
    '[[ $wv_rc -ne 0 ]] && grep -qE "no verified timestamp|osslsigncode verify failed" "$e2e/wv.out" && ! grep -q "is signed by the pinned signer" "$e2e/wv.out"'
  for nested in nested-under-other other-nested-under-pinned; do
    wv_exe="$e2e/work/$nested.exe"
    wv "${wv_org[@]}" --ca-file "$e2e/work/win-and-evil.pem" --skip-chain-verify
    check "windows-verify-pinned: refuses two signatures on one installer under the organization and EKU pin ($nested), both roots trusted" \
      '[[ $wv_rc -ne 0 ]] && ! grep -q "is signed by the pinned signer" "$e2e/wv.out"'
    wv --leaf-hash "$e2e_leaf" --ca-file "$e2e/work/win-and-evil.pem" --skip-chain-verify
    check "windows-verify-pinned: refuses two signatures on one installer under the leaf-hash pin ($nested), both roots trusted" \
      '[[ $wv_rc -ne 0 ]] && ! grep -q "is signed by the pinned signer" "$e2e/wv.out"'
  done
  check "windows-verify-pinned: the pinned signer's own second place is named as the reason" \
    'grep -q "carries more than one signature" "$e2e/wv.out"'
  wv_exe="$e2e/attached/dist/dashpay-desktop-0.1.0-windows-x64-setup.exe"
  wv --signer-org "Dash Core Test Org, Inc." --signer-eku 1.3.6.1.5.5.7.3.3 --ca-file "$e2e/work/win.crt" --skip-chain-verify
  check "windows-verify-pinned: refuses Code Signing itself as the identity EKU" \
    '[[ $wv_rc -ne 0 ]] && grep -q "must be the identity.s own EKU" "$e2e/wv.out"'
  wv --signer-org "Dash Core Test Org, Inc." --signer-eku 1.3.6.1.4.1.311.97.11.22.33.44 --skip-chain-verify
  check "windows-verify-pinned: refuses an organization and EKU pin without pinned roots" \
    '[[ $wv_rc -ne 0 ]] && grep -q "needs --ca-file" "$e2e/wv.out"'
  wv --leaf-hash "$e2e_leaf" --signer-org "Dash Core Test Org, Inc." --signer-eku 1.3.6.1.4.1.311.97.11.22.33.44 --ca-file "$e2e/work/win.crt"
  check "windows-verify-pinned: refuses both pins at once" '[[ $wv_rc -ne 0 ]] && grep -q "not both" "$e2e/wv.out"'
  wv --signer-org "Dash Core Test Org, Inc." --signer-eku 1.3.6.1.4.1.311.97.11.22.33.44 --ca-file "$e2e/work/win.crt" --skip-chain-verify \
    --expect-leaf "sha256:0000000000000000000000000000000000000000000000000000000000000000"
  check "windows-verify-pinned: refuses an installer whose signing leaf is not the detached signature's" \
    '[[ $wv_rc -ne 0 ]] && grep -q "is not the detached signature" "$e2e/wv.out"'
  wv --leaf-hash "sha256:0000000000000000000000000000000000000000000000000000000000000000" --ca-file "$e2e/work/win.crt" --skip-chain-verify
  check "windows-verify-pinned: refuses another leaf" '[[ $wv_rc -ne 0 ]] && grep -q "Leaf hash match: failed" "$e2e/wv.out"'
  # The YubiKey path (leaf-hash pin) needs a verified timestamp as well: it is not covered by the signature and
  # can be cut out of a detached one
  wv --leaf-hash "$e2e_leaf" --ca-file "$e2e/work/win.crt"
  check "windows-verify-pinned: under the leaf-hash pin too, a currently valid signature with no timestamp is refused, and told to be signed again" \
    '[[ $wv_rc -ne 0 ]] && grep -qx "Signature verification: ok" "$e2e/wv.out" && grep -q "no verified timestamp.*it carries no timestamp: sign it again" "$e2e/wv.out"'
  wv_exe="$e2e/work/tsa-signed.exe"
  wv --leaf-hash "$e2e_leaf" --ca-file "$e2e/work/win.crt" --tsa-ca-file "$e2e/work/tsa.crt"
  check "windows-verify-pinned: under the leaf-hash pin, a signature with a verified timestamp is accepted with no skip flag" \
    '[[ $wv_rc -eq 0 ]] && grep -qx "Timestamp Server Signature verification: ok" "$e2e/wv.out"'
  if [[ $wv_rc -ne 0 ]]; then cat "$e2e/wv.out" >&2 || true; fi
  wv_exe="$e2e/work/tsa-other-signed.exe"
  wv --leaf-hash "$e2e_leaf" --ca-file "$e2e/work/win.crt" --tsa-ca-file "$e2e/work/tsa.crt"
  check "windows-verify-pinned: under the leaf-hash pin, a timestamp from an authority outside the trusted roots is refused" \
    '[[ $wv_rc -ne 0 ]] && grep -qE "its timestamp does not verify under $e2e/work/tsa.crt|osslsigncode verify failed" "$e2e/wv.out" && ! grep -q "is signed by the pinned signer" "$e2e/wv.out"'
  wv_exe="$e2e/attached/dist/dashpay-desktop-0.1.0-windows-x64-setup.exe"
  yk_prod=()
  for a in "${attach_base[@]}"; do
    [[ "$a" == --skip-win-chain-verify ]] || yk_prod+=("$a")
  done
  expect_attach_fail \
    "leaf-hash pin: without the test-only skip flag, release-attach refuses a matching, currently valid signature that carries no timestamp" \
    "no verified timestamp" "$e2e/attach-leaf-nots.out" \
    "${yk_prod[@]}" --out-dir "$e2e/attached-leaf-nots"

  printf -- '-----BEGIN PKCS7-----\nAAAA\n-----END PKCS7-----\n' > "$e2e/work/garbage.pem"
  leaf_rc=0
  python3 "$here/windows-signer-leaf.py" "$e2e/work/garbage.pem" "Dash Core Test Org, Inc." 1.3.6.1.4.1.311.97.11.22.33.44 > "$e2e/leaf-garbage.out" 2>&1 || leaf_rc=$?
  check "windows-signer-leaf: refuses a signature that is not DER" '[[ $leaf_rc -ne 0 ]] && grep -q "refusing" "$e2e/leaf-garbage.out"'
  signer_noca=()
  drop=0
  for a in "${attach_base[@]}"; do
    if ((drop)); then drop=0; continue; fi
    if [[ "$a" == --win-ca-file ]]; then drop=1; continue; fi
    signer_noca+=("$a")
  done
  expect_attach_fail \
    "windows_signer: release-attach refuses an organization and EKU pin without a pinned root" \
    "windows_signer needs --win-ca-file" "$e2e/attach-signer-noca.out" \
    "${signer_noca[@]}" "${signer_ids[@]}" --out-dir "$e2e/attached-signer-noca"
  cp -R "$e2e/sigs" "$e2e/sigs-planted"
  cp "$e2e/work/planted.exe.pem" "$e2e/sigs-planted/win/dashpay-desktop-0.1.0-windows-x64-setup.exe.pem"
  planted_leaf=$(python3 "$here/windows-signer-leaf.py" "$e2e/work/planted.exe.pem" "Dash Core Test Org, Inc." 1.3.6.1.4.1.311.97.11.22.33.44 2>/dev/null || true)
  check "windows_signer: the pinned publisher's certificate is found in another signer's signature (the case the next check refuses)" \
    '[[ "$planted_leaf" == "$e2e_leaf" ]]'
  expect_attach_fail \
    "windows_signer: release-attach refuses another signer's signature that carries the pinned publisher's certificate, even with both roots trusted" \
    "Failed|failed|mismatch" "$e2e/attach-signer-planted.out" \
    "${attach_base[@]}" "${signer_ids[@]}" --sigs-dir "$e2e/sigs-planted" --win-ca-file "$e2e/work/win-and-evil.pem" --out-dir "$e2e/attached-signer-planted"
  check "windows_signer: nothing is left attached from the refused signature" \
    '[[ ! -e "$e2e/attached-signer-planted/signed-manifest.json" ]]'

  # unpack-signatures.py: what release-sign.yml's signing job hands to the publish job. Without COPYFILE_DISABLE, macOS
  # tar adds a `._` member for each file with extended attributes.
  up=$e2e/unpack
  mkdir -p "$up/src/sigs/osx/DashPay Desktop.app" "$up/src/sigs/win" "$up/out-ok" "$up/out-link" "$up/out-outside" "$up/out-dotdot" "$up/src-outside/other"
  echo sums > "$up/src/sigs/unsigned.SHA256SUMS"
  echo m > "$up/src/sigs/osx/DashPay Desktop.app/manifest.json"
  echo p > "$up/src/sigs/win/setup.exe.pem"
  COPYFILE_DISABLE=1 tar -cf "$up/ok.tar" -C "$up/src" sigs
  up_rc=0
  python3 "$here/unpack-signatures.py" "$up/ok.tar" "$up/out-ok" > "$up/ok.out" 2>&1 || up_rc=$?
  check "unpack-signatures: unpacks the signature tree as packed" \
    '[[ $up_rc -eq 0 ]] && diff -r "$up/src/sigs" "$up/out-ok/sigs" >/dev/null'
  ln -s /etc/hosts "$up/src/sigs/win/link"
  COPYFILE_DISABLE=1 tar -cf "$up/link.tar" -C "$up/src" sigs
  rm "$up/src/sigs/win/link"
  echo x > "$up/src-outside/other/file"
  COPYFILE_DISABLE=1 tar -cf "$up/outside.tar" -C "$up/src-outside" other
  python3 - "$up/dotdot.tar" <<'PY'
import io, sys, tarfile
with tarfile.open(sys.argv[1], "w") as tar:
    info = tarfile.TarInfo("sigs/../../escaped")
    info.size = 1
    tar.addfile(info, io.BytesIO(b"x"))
PY
  python3 - "$up/absolute.tar" <<'PY'
import io, sys, tarfile
with tarfile.open(sys.argv[1], "w") as tar:
    info = tarfile.TarInfo("/sigs/absolute")
    info.size = 1
    tar.addfile(info, io.BytesIO(b"x"))
PY
  mkdir -p "$up/out-absolute"
  for bad in link outside dotdot absolute; do
    up_rc=0
    python3 "$here/unpack-signatures.py" "$up/$bad.tar" "$up/out-$bad" > "$up/$bad.out" 2>&1 || up_rc=$?
    check "unpack-signatures: refuses an archive with a member that is $bad, writing nothing" \
      '[[ $up_rc -ne 0 && -z "$(ls -A "$up/out-$bad")" && ! -e "$up/escaped" ]] && grep -q "refusing" "$up/$bad.out"'
  done
  up_rc=0
  python3 "$here/unpack-signatures.py" "$up/ok.tar" "$up/out-ok" > "$up/again.out" 2>&1 || up_rc=$?
  check "unpack-signatures: refuses a directory that is not empty" '[[ $up_rc -ne 0 ]]'

  # A stable release never carries latest.json: release-attach refuses an updater/ directory, even a validly signed
  # latest.json (0.3.0 installs read it with a retired key) and even an empty directory.
  for cfile in latest.json latest-badkey.json ""; do
    cname=${cfile%.json}; cname=${cname:-empty}
    cp -R "$e2e/sigs" "$e2e/sigs-feed-$cname"
    mkdir -p "$e2e/sigs-feed-$cname/updater"
    [[ -z "$cfile" ]] || cp "$e2e/work/$cfile" "$e2e/sigs-feed-$cname/updater/latest.json"
    expect_attach_fail \
      "stable: release-attach refuses signatures that carry updater/ ($cname)" \
      "carries no latest.json" "$e2e/attach-feed-$cname.out" \
      "${attach_base[@]}" --sigs-dir "$e2e/sigs-feed-$cname" --out-dir "$e2e/attached-feed-$cname"
  done
  # The stable update manifest: required on a stable release, verified as the app verifies it, refused on a candidate
  stable_case() { # name [source dir under work/]: sigs-stable-<name> with that pair, or without stable/
    rm -rf "$e2e/sigs-stable-$1"; cp -R "$e2e/sigs" "$e2e/sigs-stable-$1"; rm -rf "$e2e/sigs-stable-$1/stable"
    if [[ -n "${2:-}" ]]; then mkdir "$e2e/sigs-stable-$1/stable"; cp "$e2e/work/$2"/stable-update.json* "$e2e/sigs-stable-$1/stable/"; fi
  }
  stable_case relkey stable-relkey
  rel_rc=0
  PATH="$attach_path" "$here/release-attach.sh" "${attach_base[@]}" --sigs-dir "$e2e/sigs-stable-relkey" --out-dir "$e2e/attached-stable-relkey" > "$e2e/attach-stable-relkey.out" 2>&1 || rel_rc=$?
  check "stable manifest: a pair signed by the release key (not the backup) is accepted too" \
    '[[ $rel_rc -eq 0 ]] && grep -q "primary $e2e_fpr" "$e2e/attach-stable-relkey.out" && [[ -s "$e2e/attached-stable-relkey/feed/stable-update.json.asc" ]]'
  for case_spec in \
    "missing::missing .*stable-update.json: a stable release carries" \
    "atk:stable-atk:not one good signature by the pinned release key or backup key" \
    "badver:stable-badver:not a current manifest of 0.1.0" \
    "badhash:stable-badhash:not a current manifest of 0.1.0" \
    "expired:stable-expired:not a current manifest of 0.1.0" \
    "future:stable-future:not a current manifest of 0.1.0" \
    "extrakey:stable-extrakey:not a current manifest of 0.1.0" \
    "textmode:stable-textmode:not a binary signature" \
    "badsize:stable-badsize:windows-x86_64-nsis entry does not match the attached"; do
    IFS=: read -r cname csrc cpat <<<"$case_spec"
    stable_case "$cname" "$csrc"
    expect_attach_fail "stable manifest ($cname): release-attach refuses it" "$cpat" "$e2e/attach-stable-$cname.out" \
      "${attach_base[@]}" --sigs-dir "$e2e/sigs-stable-$cname" --out-dir "$e2e/attached-stable-$cname"
  done
  check "stable manifest: every refusal but the size check came before anything was attached" \
    '[[ -z "$(ls -A "$e2e/attached-stable-atk" 2>/dev/null)" && -z "$(ls -A "$e2e/attached-stable-badhash" 2>/dev/null)" && -z "$(ls -A "$e2e/attached-stable-missing" 2>/dev/null)" ]]'
  stable_case halfpair stable-relkey; rm "$e2e/sigs-stable-halfpair/stable/stable-update.json.asc"
  expect_attach_fail "stable manifest: a manifest without its signature is refused" "missing .*stable-update.json.asc" \
    "$e2e/attach-stable-halfpair.out" "${attach_base[@]}" --sigs-dir "$e2e/sigs-stable-halfpair" --out-dir "$e2e/attached-stable-halfpair"
  expect_attach_fail "stable manifest: refused when the backup key is not pinned" "pinned PGP backup fingerprint must be 40 hex" \
    "$e2e/attach-stable-nobackup.out" "${attach_base[@]}" --pgp-backup-fingerprint REPLACE_WITH_40_HEX --out-dir "$e2e/attached-stable-nobackup"
  # Nor a SHA256SUMS that lists latest.json
  cp -R "$e2e/sigs" "$e2e/sigs-sums-latest"
  printf '%064d  latest.json\n' 0 >> "$e2e/sigs-sums-latest/SHA256SUMS"
  expect_attach_fail \
    "stable: release-attach refuses a SHA256SUMS that lists latest.json" \
    "SHA256SUMS must list 8 files" "$e2e/attach-sums-latest.out" \
    "${attach_base[@]}" --sigs-dir "$e2e/sigs-sums-latest" --out-dir "$e2e/attached-sums-latest"

  # SHA256SUMS mismatch at attach (validly PGP-signed SHA256SUMS with a tampered asset hash)
  cp -R "$e2e/sigs" "$e2e/sigs-badsums"
  cp "$e2e/work/SHA256SUMS.bad" "$e2e/sigs-badsums/SHA256SUMS"
  cp "$e2e/work/SHA256SUMS.bad.asc" "$e2e/sigs-badsums/SHA256SUMS.asc"
  expect_attach_fail \
    "release-attach: refuses SHA256SUMS mismatch for a final asset" \
    "SHA-256 mismatch" "$e2e/attach-badsums.out" \
    "${attach_base[@]}" --sigs-dir "$e2e/sigs-badsums" --out-dir "$e2e/attached-badsums"

  # Signed release candidate (docs/release/RC-SIGNING.md): attach, verify and publish a candidate with no updater feed
  rc_attach_base=("${attach_base[@]}" --version 0.1.0-rc.1 --unsigned-dir "$e2e/rc-unsigned"
    --sigs-dir "$e2e/rc-sigs" --signed-dmg "$e2e/work/dashpay-desktop-0.1.0-rc.1-macos-universal.dmg")
  rc_attach_rc=0
  PATH="$attach_path" "$here/release-attach.sh" "${rc_attach_base[@]}" --out-dir "$e2e/rc-attached" > "$e2e/rc-attach.out" 2>&1 || rc_attach_rc=$?
  check "signed RC: release-attach verifies the candidate's Windows+macOS sigs and PGP over 7 files; 9-file manifest, empty feed" \
    '[[ $rc_attach_rc -eq 0 && -z "$(ls -A "$e2e/rc-attached/feed")" ]] && jq -e --arg fpr "$e2e_fpr" ".pgp_fpr == \$fpr and (.files | length) == 9 and (.files | has(\"latest.json\") | not)" "$e2e/rc-attached/signed-manifest.json" >/dev/null && grep -qF "all 7 final release files match SHA256SUMS" "$e2e/rc-attach.out"'
  if [[ $rc_attach_rc -ne 0 ]]; then cat "$e2e/rc-attach.out" >&2 || true; fi
  fs_reset
  SIGNED_MANIFEST=$e2e/rc-attached/signed-manifest.json FEED=$e2e/rc-attached/feed DIST=$e2e/rc-attached/dist \
    DW_SIGNED_DISPATCH=1 DW_SIGNING_REQUIRED=1 run workflow_dispatch refs/tags/v0.1.0-rc.1 "$c2" 0.1.0-rc.1
  check "signed RC: release-attach -> release-publish (signed dispatch) publishes the 9 verified assets as a prerelease" \
    '[[ $status -eq 0 && $(ls "$OUT/attest" | wc -l) -eq 9 ]] && log_has "release create v0.1.0-rc.1 " && log_has "--prerelease" && log_has "/attest/SHA256SUMS.asc" && ! log_has "latest.json"'
  cp -R "$e2e/rc-sigs" "$e2e/rc-sigs-stable"
  cp -R "$e2e/sigs/stable" "$e2e/rc-sigs-stable/stable"
  expect_attach_fail \
    "signed RC: release-attach refuses a candidate whose signatures carry a stable update manifest" \
    "carries no stable update manifest" "$e2e/rc-attach-stable.out" \
    "${rc_attach_base[@]}" --sigs-dir "$e2e/rc-sigs-stable" --out-dir "$e2e/rc-attached-stable"
  cp -R "$e2e/rc-sigs" "$e2e/rc-sigs-feed"
  mkdir -p "$e2e/rc-sigs-feed/updater"
  expect_attach_fail \
    "signed RC: release-attach refuses a candidate whose signatures carry an updater/ directory, even an empty one" \
    "publishes no updater feed" "$e2e/rc-attach-feed.out" \
    "${rc_attach_base[@]}" --sigs-dir "$e2e/rc-sigs-feed" --out-dir "$e2e/rc-attached-feed"
  cp -R "$e2e/rc-sigs" "$e2e/rc-sigs-stablesums"
  cp "$e2e/sigs/SHA256SUMS" "$e2e/sigs/SHA256SUMS.asc" "$e2e/rc-sigs-stablesums/"
  expect_attach_fail \
    "signed RC: release-attach refuses a validly signed SHA256SUMS that lists other files" \
    "SHA256SUMS must list 7 files" "$e2e/rc-attach-stablesums.out" \
    "${rc_attach_base[@]}" --sigs-dir "$e2e/rc-sigs-stablesums" --out-dir "$e2e/rc-attached-stablesums"

  # A candidate signed by release-sign.yml (--ci-signed): SHA256SUMS.asc is CI's own key's, pinned apart from the
  # release key, and that key verifies a candidate signed in CI and nothing else
  e2e_ci_fpr=$(cat "$e2e/work/ci.fpr")
  ci_pin=(--identities-file "$e2e/work/identities-ci.json" --ci-pgp-pubkey "$e2e/work/ci-release-key.asc")
  cp -R "$e2e/rc-sigs" "$e2e/rc-sigs-ci"
  cp "$e2e/work/SHA256SUMS.rc.ci.asc" "$e2e/rc-sigs-ci/SHA256SUMS.asc"
  cp -R "$e2e/sigs" "$e2e/sigs-ci"
  cp "$e2e/work/SHA256SUMS.stable.ci.asc" "$e2e/sigs-ci/SHA256SUMS.asc"
  ci_rc=0
  PATH="$attach_path" "$here/release-attach.sh" "${rc_attach_base[@]}" "${ci_pin[@]}" --ci-signed --sigs-dir "$e2e/rc-sigs-ci" \
    --out-dir "$e2e/rc-attached-ci" > "$e2e/rc-attach-ci.out" 2>&1 || ci_rc=$?
  check "CI-signed candidate: release-attach verifies SHA256SUMS.asc against CI's own pinned key and records it" \
    '[[ $ci_rc -eq 0 ]] && jq -e --arg f "$e2e_ci_fpr" ".pgp_fpr == \$f and (.files | length) == 9" "$e2e/rc-attached-ci/signed-manifest.json" >/dev/null'
  if [[ $ci_rc -ne 0 ]]; then cat "$e2e/rc-attach-ci.out" >&2 || true; fi
  expect_attach_fail \
    "CI-signed candidate: release-attach refuses a SHA256SUMS.asc made by the release key" \
    "gpg --verify failed|expected" "$e2e/rc-attach-ci-relkey.out" \
    "${rc_attach_base[@]}" "${ci_pin[@]}" --ci-signed --out-dir "$e2e/rc-attached-ci-relkey"
  expect_attach_fail \
    "CI key: a candidate published without --ci-signed is refused when CI's key made its SHA256SUMS.asc" \
    "gpg --verify failed|expected" "$e2e/rc-attach-ci-local.out" \
    "${rc_attach_base[@]}" "${ci_pin[@]}" --sigs-dir "$e2e/rc-sigs-ci" --out-dir "$e2e/rc-attached-ci-local"
  expect_attach_fail \
    "CI key: a stable release is refused when CI's key made its SHA256SUMS.asc, a valid signature by a pinned key" \
    "gpg --verify failed|expected" "$e2e/attach-ci-stable.out" \
    "${attach_base[@]}" "${ci_pin[@]}" --sigs-dir "$e2e/sigs-ci" --out-dir "$e2e/attached-ci-stable"
  ci_valid=$(GNUPGHOME=$(umask 077 && mktemp -d /tmp/dwcv.XXXXXX) bash -c '[[ -n "$GNUPGHOME" ]] || exit 1; gpg --batch --quiet --import "$1" && gpg --batch --status-fd 1 --verify "$2" "$3" 2>/dev/null | grep -c "^\[GNUPG:\] GOODSIG"; gpgconf --kill all >/dev/null 2>&1; rm -rf "$GNUPGHOME"' _ "$e2e/work/ci-release-key.asc" "$e2e/sigs-ci/SHA256SUMS.asc" "$e2e/sigs-ci/SHA256SUMS")
  check "CI key: that stable SHA256SUMS.asc is a good signature under CI's key" '[[ "$ci_valid" == 1 ]]'
  # Both public keys in the one file that gets imported: only the fingerprint pin is left to tell them apart
  cat "$e2e/work/release-key.asc" "$e2e/work/ci-release-key.asc" > "$e2e/work/both-keys.asc"
  expect_attach_fail \
    "CI key: a stable release signed by CI's key is refused by the fingerprint pin even when the release key file carries CI's key too" \
    "signed by primary key $e2e_ci_fpr, expected $e2e_fpr" "$e2e/attach-ci-stable-both.out" \
    "${attach_base[@]}" "${ci_pin[@]}" --pgp-pubkey "$e2e/work/both-keys.asc" --sigs-dir "$e2e/sigs-ci" --out-dir "$e2e/attached-ci-stable-both"
  expect_attach_fail \
    "CI-signed candidate: a release-key signature is refused by the fingerprint pin even when CI's key file carries the release key too" \
    "signed by primary key $e2e_fpr, expected $e2e_ci_fpr" "$e2e/rc-attach-ci-both.out" \
    "${rc_attach_base[@]}" --identities-file "$e2e/work/identities-ci.json" --ci-pgp-pubkey "$e2e/work/both-keys.asc" --ci-signed --out-dir "$e2e/rc-attached-ci-both"
  cp "$e2e/work/ci-release-key.asc" "$e2e/rc-sigs-ci/ci-release-key.asc"
  expect_attach_fail \
    "CI-signed candidate: release-attach refuses CI's public key loaded from inside --sigs-dir" \
    "refusing PGP public key loaded from inside --sigs-dir" "$e2e/rc-attach-ci-path.out" \
    "${rc_attach_base[@]}" --identities-file "$e2e/work/identities-ci.json" --ci-pgp-pubkey "$e2e/rc-sigs-ci/ci-release-key.asc" --ci-signed \
    --sigs-dir "$e2e/rc-sigs-ci" --out-dir "$e2e/rc-attached-ci-path"
  rm -f "$e2e/rc-sigs-ci/ci-release-key.asc"
  expect_attach_fail \
    "CI key: --ci-signed is refused for a stable release, even with CI's signature and pin in place" \
    "CI signs release candidates only" "$e2e/attach-ci-stable-flag.out" \
    "${attach_base[@]}" "${ci_pin[@]}" --ci-signed --sigs-dir "$e2e/sigs-ci" --out-dir "$e2e/attached-ci-stable-flag"
  check "CI key: nothing was attached for the stable release in either case" \
    '[[ ! -e "$e2e/attached-ci-stable/signed-manifest.json" && ! -e "$e2e/attached-ci-stable-flag/signed-manifest.json" ]]'
  expect_attach_fail \
    "CI key: release-attach refuses identities whose CI key is the release key" \
    "ci_pgp_fingerprint is the release key" "$e2e/attach-ci-same.out" \
    "${attach_base[@]}" --identities-file "$e2e/work/identities-ci-same.json" --out-dir "$e2e/attached-ci-same"
  expect_attach_fail \
    "CI-signed candidate: release-attach refuses --ci-signed while ci_pgp_fingerprint is not pinned" \
    "pinned CI PGP fingerprint must be 40 hex" "$e2e/rc-attach-ci-nopin.out" \
    "${rc_attach_base[@]}" --ci-signed --ci-pgp-pubkey "$e2e/work/ci-release-key.asc" --sigs-dir "$e2e/rc-sigs-ci" --out-dir "$e2e/rc-attached-ci-nopin"
  check "release-publish-signed.yml passes --ci-signed only for signatures from the signing job, and refuses those for a stable tag" \
    '[[ $(grep -c -- "--ci-signed" "$here/../../.github/workflows/release-publish-signed.yml") -eq 1 ]] && grep -qF -- "[[ -z \"\$SIGNED_ARTIFACT\" ]] || args+=(--ci-signed)" "$here/../../.github/workflows/release-publish-signed.yml" && grep -qF "signed_artifact is for a release candidate" "$here/../../.github/workflows/release-publish-signed.yml"'

  # fetch-windows-signature.sh: release-sign.yml takes the YubiKey's signature from one commit on this
  # repository's branch detached-sigs/<tag>, as blobs, into a job that later holds keys
  fw=$e2e/fetch-win
  fw_exe=dashpay-desktop-0.1.0-rc.1-windows-x64-setup.exe
  mkdir -p "$fw/repo"
  fw_git() { git -C "$fw/repo" -c user.name=t -c user.email=t@example.com -c commit.gpgsign=false -c init.defaultBranch=main "$@"; }
  fw_commit() { # fw_commit <branch>: commit the work tree on a fresh branch; prints its hash
    fw_git checkout --quiet --orphan "$1" && fw_git add -A && fw_git commit --quiet -m "$1" && fw_git rev-parse HEAD
  }
  fw_git init --quiet
  mkdir -p "$fw/repo/v0.1.0-rc.1/win"
  cp "$e2e/rc-sigs/unsigned.SHA256SUMS" "$fw/repo/v0.1.0-rc.1/"
  cp "$e2e/rc-sigs/win/$fw_exe.pem" "$fw/repo/v0.1.0-rc.1/win/"
  fw_good=$(fw_commit good)
  echo tampered >> "$fw/repo/v0.1.0-rc.1/unsigned.SHA256SUMS"
  fw_other=$(fw_commit other-build)
  cp "$e2e/rc-sigs/unsigned.SHA256SUMS" "$fw/repo/v0.1.0-rc.1/"
  mv "$fw/repo/v0.1.0-rc.1/win/$fw_exe.pem" "$fw/repo/v0.1.0-rc.1/real.pem"
  ln -s ../real.pem "$fw/repo/v0.1.0-rc.1/win/$fw_exe.pem"
  fw_link=$(fw_commit linked)
  rm -rf "$fw/repo/v0.1.0-rc.1"
  mkdir -p "$fw/repo/win"
  cp "$e2e/rc-sigs/unsigned.SHA256SUMS" "$fw/repo/"
  cp "$e2e/rc-sigs/win/$fw_exe.pem" "$fw/repo/win/"
  fw_root=$(fw_commit root-layout)
  printf 'not a directory\n' > "$fw/repo/v0.1.0-rc.1"
  fw_tagfile=$(fw_commit tag-is-a-file)
  rm -f "$fw/repo/v0.1.0-rc.1"
  head -c 1048577 /dev/zero > "$fw/repo/win/$fw_exe.pem"
  fw_big=$(fw_commit oversized)
  : > "$fw/repo/win/$fw_exe.pem"
  fw_empty=$(fw_commit empty)
  printf -- '-----BEGIN PKCS7-----\nAAAA\n-----END PKCS7-----\n' > "$fw/repo/win/$fw_exe.pem"
  fw_garbage=$(fw_commit garbage)
  fw_run() { # fw_run <name> <commit> [<tip of detached-sigs/<tag>>|-]: as release-sign.yml runs it; sets $fw_rc; output in $fw/<name>.out
    fw_rc=0
    fw_git branch --quiet -D detached-sigs/v0.1.0-rc.1 2>/dev/null || true
    [[ "${3:-$2}" == - ]] || fw_git branch --quiet -f detached-sigs/v0.1.0-rc.1 "${3:-$2}"
    rm -rf "${fw:?}/$1" && mkdir -p "$fw/$1/sigs" "$fw/$1/out"
    cp "$e2e/rc-sigs/unsigned.SHA256SUMS" "$fw/$1/sigs/"
    "$here/../release/fetch-windows-signature.sh" --repo-url "$fw/repo" --commit "$2" --tag v0.1.0-rc.1 \
      --unsigned-dir "$e2e/rc-unsigned" --sigs-dir "$fw/$1/sigs" --out-dir "$fw/$1/out" --ca-file "$e2e/work/win.crt" \
      > "$fw/$1.out" 2>&1 || fw_rc=$?
  }
  fw_run good "$fw_good"
  check "fetch-windows-signature: attaches the signature of the named commit, giving the installer release-attach gives" \
    '[[ $fw_rc -eq 0 ]] && cmp -s "$fw/good/out/dist/$fw_exe" "$e2e/rc-attached/dist/$fw_exe" && cmp -s "$fw/good/sigs/win/$fw_exe.pem" "$e2e/rc-sigs/win/$fw_exe.pem"'
  if [[ $fw_rc -ne 0 ]]; then cat "$fw/good.out" >&2 || true; fi
  fw_run root "$fw_root"
  check "fetch-windows-signature: reads the files from the commit's root when it has no directory for the tag" \
    '[[ $fw_rc -eq 0 ]] && cmp -s "$fw/root/out/dist/$fw_exe" "$e2e/rc-attached/dist/$fw_exe"'
  fw_run branch good
  check "fetch-windows-signature: refuses a branch name, which a later push could move" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/branch/out/dist" && ! -e "$fw/branch/sigs/win" ]] && grep -q "full 40-hex commit" "$fw/branch.out"'
  fw_run other "$fw_other"
  check "fetch-windows-signature: refuses a signature made over another build" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/other/out/dist" && ! -e "$fw/other/sigs/win" ]] && grep -q "signed over another build" "$fw/other.out"'
  fw_run link "$fw_link"
  check "fetch-windows-signature: refuses a signature file that is a link in the commit, writing no installer" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/link/out/dist" && ! -e "$fw/link/sigs/win" ]] && grep -q "is not a regular file" "$fw/link.out"'
  fw_run not-tip "$fw_root" "$fw_good"
  check "fetch-windows-signature: refuses a commit that is not the tip of detached-sigs/<tag>, though the repository serves it" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/not-tip/out/dist" && ! -e "$fw/not-tip/sigs/win" ]] && grep -q "is not the tip of branch detached-sigs/v0.1.0-rc.1" "$fw/not-tip.out" && grep -q "which is at $fw_good" "$fw/not-tip.out"'
  fw_run no-branch "$fw_good" -
  check "fetch-windows-signature: refuses a commit when the repository has no branch detached-sigs/<tag>" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/no-branch/out/dist" && ! -e "$fw/no-branch/sigs/win" ]] && grep -q "could not fetch branch detached-sigs/v0.1.0-rc.1" "$fw/no-branch.out"'
  fw_git branch --quiet -f v0.1.0-rc.1 "$fw_good"
  fw_run bare-tag-branch "$fw_good" -
  check "fetch-windows-signature: a branch named only after the tag (the old layout) is not detached-sigs/<tag>" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/bare-tag-branch/out/dist" && ! -e "$fw/bare-tag-branch/sigs/win" ]] && grep -q "could not fetch branch detached-sigs/v0.1.0-rc.1" "$fw/bare-tag-branch.out"'
  fw_git branch --quiet -D v0.1.0-rc.1
  fw_git branch --quiet -f x/refs/heads/detached-sigs/v0.1.0-rc.1 "$fw_good"
  fw_run suffix "$fw_good" -
  check "fetch-windows-signature: a branch whose name only ends in refs/heads/detached-sigs/<tag> is not the tag's branch" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/suffix/out/dist" && ! -e "$fw/suffix/sigs/win" ]] && grep -q "could not fetch branch detached-sigs/v0.1.0-rc.1" "$fw/suffix.out"'
  fw_git branch --quiet -D x/refs/heads/detached-sigs/v0.1.0-rc.1
  fw_run tagfile "$fw_tagfile"
  check "fetch-windows-signature: refuses a commit whose entry for the tag is not a directory, and does not fall back to its root" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/tagfile/out/dist" && ! -e "$fw/tagfile/sigs/win" ]] && grep -q "is not a directory" "$fw/tagfile.out"'
  fw_run big "$fw_big"
  check "fetch-windows-signature: refuses a signature file larger than one mebibyte" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/big/out/dist" && ! -e "$fw/big/sigs/win" ]] && grep -q "is empty or larger than 1048576 bytes" "$fw/big.out"'
  fw_run empty "$fw_empty"
  check "fetch-windows-signature: refuses an empty signature file" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/empty/out/dist" && ! -e "$fw/empty/sigs/win" ]] && grep -q "is empty or larger than 1048576 bytes" "$fw/empty.out"'
  fw_run garbage "$fw_garbage"
  check "fetch-windows-signature: a signature that does not attach leaves nothing where the next steps read" \
    '[[ $fw_rc -ne 0 && ! -e "$fw/garbage/out/dist" && ! -e "$fw/garbage/sigs/win" ]] && grep -q "does not attach" "$fw/garbage.out"'

  # push-detached-sigs.sh: the signer stores the signatures on detached-sigs/<tag> of this repository; what it
  # pushes is what fetch-windows-signature.sh and release-publish-signed.yml read
  pd=$e2e/push-sigs
  mkdir -p "$pd"
  git init --quiet --bare "$pd/remote.git"
  git init --quiet "$pd/clone"
  pd_git() { git -C "$pd/clone" "$@"; }
  pd_git config user.name t && pd_git config user.email t@example.com && pd_git config commit.gpgsign false
  pd_git remote add origin "$pd/remote.git"
  cp -R "$e2e/rc-sigs" "$pd/sigs"
  pd_run() { # pd_run <name> <sigs dir>: sets $pd_rc and $pd_commit (the last line); output in $pd/<name>.out
    pd_rc=0
    (cd "$pd/clone" && "$here/../release/push-detached-sigs.sh" --tag v0.1.0-rc.1 --sigs-dir "$2") > "$pd/$1.out" 2>&1 || pd_rc=$?
    pd_commit=$(tail -n 1 "$pd/$1.out")
  }
  pd_tip() { git -C "$pd/remote.git" rev-parse --verify --quiet refs/heads/detached-sigs/v0.1.0-rc.1 || true; }
  pd_run first "$pd/sigs"
  pd_first=$pd_commit
  pd_want=$(cd "$pd/sigs" && find . -type f | sed 's|^\./|v0.1.0-rc.1/|' | LC_ALL=C sort)
  check "push-detached-sigs: pushes every file of the signatures directory, under <tag>/ only, as a first commit with no parent" \
    '[[ $pd_rc -eq 0 && "$pd_first" =~ ^[0-9a-f]{40}$ && "$(pd_tip)" == "$pd_first" ]] && [[ "$(git -C "$pd/remote.git" ls-tree -r --name-only "$pd_first")" == "$pd_want" ]] && [[ "$(git -C "$pd/remote.git" rev-list --parents -n 1 "$pd_first")" == "$pd_first" ]] && git -C "$pd/remote.git" cat-file blob "$pd_first:v0.1.0-rc.1/win/$fw_exe.pem" | cmp -s - "$pd/sigs/win/$fw_exe.pem"'
  if [[ $pd_rc -ne 0 ]]; then cat "$pd/first.out" >&2 || true; fi
  rm -rf "$fw/pushed-ok" && mkdir -p "$fw/pushed-ok/sigs" "$fw/pushed-ok/out" && cp "$e2e/rc-sigs/unsigned.SHA256SUMS" "$fw/pushed-ok/sigs/"
  pd_fw_rc=0
  "$here/../release/fetch-windows-signature.sh" --repo-url "$pd/remote.git" --commit "$pd_first" --tag v0.1.0-rc.1 \
    --unsigned-dir "$e2e/rc-unsigned" --sigs-dir "$fw/pushed-ok/sigs" --out-dir "$fw/pushed-ok/out" --ca-file "$e2e/work/win.crt" \
    > "$fw/pushed-ok.out" 2>&1 || pd_fw_rc=$?
  check "push-detached-sigs: release-sign.yml's fetch-windows-signature.sh attaches what it pushed" \
    '[[ $pd_fw_rc -eq 0 ]] && cmp -s "$fw/pushed-ok/out/dist/$fw_exe" "$e2e/rc-attached/dist/$fw_exe"'
  pd_run again "$pd/sigs"
  check "push-detached-sigs: pushing the same files again adds no commit" \
    '[[ $pd_rc -eq 0 && "$pd_commit" == "$pd_first" && "$(pd_tip)" == "$pd_first" ]] && grep -q "already holds exactly these" "$pd/again.out"'
  printf 'resigned\n' >> "$pd/sigs/SHA256SUMS"
  pd_run resign "$pd/sigs"
  check "push-detached-sigs: signing again for the tag adds a commit on top of the branch, never a forced one" \
    '[[ $pd_rc -eq 0 && "$pd_commit" != "$pd_first" && "$(pd_tip)" == "$pd_commit" && "$(git -C "$pd/remote.git" rev-parse "$pd_commit^")" == "$pd_first" ]]'
  pd_second=$(pd_tip)
  cp -R "$e2e/rc-sigs" "$pd/extra" && printf 'x\n' > "$pd/extra/dash-wallet-0.1.0-rc.1-windows-x64-setup.exe"
  pd_run extra "$pd/extra"
  check "push-detached-sigs: refuses a file that is not a detached signature, and pushes nothing" \
    '[[ $pd_rc -ne 0 && "$(pd_tip)" == "$pd_second" ]] && grep -q "unexpected file dash-wallet-0.1.0-rc.1-windows-x64-setup.exe" "$pd/extra.out"'
  cp -R "$e2e/rc-sigs" "$pd/key" && printf -- '-----BEGIN PGP PRIVATE KEY BLOCK-----\n' >> "$pd/key/SHA256SUMS.asc"
  pd_run key "$pd/key"
  check "push-detached-sigs: refuses a file that looks like a private key, and pushes nothing" \
    '[[ $pd_rc -ne 0 && "$(pd_tip)" == "$pd_second" ]] && grep -q "looks like it holds a private key" "$pd/key.out"'
  cp -R "$e2e/rc-sigs" "$pd/link" && rm "$pd/link/SHA256SUMS" && ln -s unsigned.SHA256SUMS "$pd/link/SHA256SUMS"
  pd_run link "$pd/link"
  check "push-detached-sigs: refuses a link in the signatures directory, and pushes nothing" \
    '[[ $pd_rc -ne 0 && "$(pd_tip)" == "$pd_second" ]] && grep -q "neither a file nor a directory" "$pd/link.out"'
  pd_cs=$(cd "$pd/sigs" && find osx -name '*.cs' | head -n 1)
  cp -R "$e2e/rc-sigs" "$pd/bigcs" && head -c 1400000 /dev/urandom > "$pd/bigcs/$pd_cs"
  pd_run bigcs "$pd/bigcs"
  check "push-detached-sigs: takes a code signature the size of the real x86_64 slice's (1.4 MB)" \
    '[[ $pd_rc -eq 0 && "$(pd_tip)" == "$pd_commit" && "$pd_commit" != "$pd_second" ]]'
  pd_third=$(pd_tip)
  cp -R "$e2e/rc-sigs" "$pd/hugecs" && head -c 16777217 /dev/zero > "$pd/hugecs/$pd_cs"
  pd_run hugecs "$pd/hugecs"
  check "push-detached-sigs: refuses a code signature larger than 16 MiB" \
    '[[ $pd_rc -ne 0 && "$(pd_tip)" == "$pd_third" ]] && grep -q "larger than 16777216 bytes" "$pd/hugecs.out"'
  cp -R "$e2e/rc-sigs" "$pd/osxextra" && printf 'x\n' > "$pd/osxextra/osx/stable-updater.key"
  pd_run osxextra "$pd/osxextra"
  check "push-detached-sigs: refuses a file under osx/ that is not a macOS detached signature" \
    '[[ $pd_rc -ne 0 && "$(pd_tip)" == "$pd_third" ]] && grep -q "unexpected file osx/stable-updater.key" "$pd/osxextra.out"'
  cp -R "$e2e/rc-sigs" "$pd/stable" && cp -R "$e2e/sigs/stable" "$pd/stable/stable"
  pd_run stable "$pd/stable"
  check "push-detached-sigs: carries stable/stable-update.json and its signature" \
    '[[ $pd_rc -eq 0 && "$(pd_tip)" == "$pd_commit" ]] && git -C "$pd/remote.git" ls-tree -r --name-only "$pd_commit" | grep -qx "v0.1.0-rc.1/stable/stable-update.json.asc"'
  pd_fourth=$(pd_tip)
  cp -R "$pd/stable" "$pd/stableextra" && printf '{}\n' > "$pd/stableextra/stable/latest.json"
  pd_run stableextra "$pd/stableextra"
  check "push-detached-sigs: refuses anything else under stable/" \
    '[[ $pd_rc -ne 0 && "$(pd_tip)" == "$pd_fourth" ]] && grep -q "unexpected file stable/latest.json" "$pd/stableextra.out"'

  # pin-release-keys.sh: the owner pins the release key and the backup key in one pull request; nothing is written
  # unless every check passes
  pk=$e2e/pin-keys
  pk_tree() { # pk_tree <dir>: the files the script reads and writes, as at the tag
    rm -rf "$1" && mkdir -p "$1/docs/release" "$1/ci/release"
    cp "$here/../../docs/release/signing-identities.json" "$here/../../docs/release/release-key.asc" \
      "$here/../../docs/release/release-backup-key.asc" "$here/../../docs/release/ci-release-key.asc" "$1/docs/release/"
    cp "$here/../release/pin-release-keys.sh" "$1/ci/release/"
  }
  mkdir -p "$pk"
  pk_gnupg=$(mktemp -d /tmp/dwpk.XXXXXX) && chmod 700 "$pk_gnupg"
  pk_gen() { # pk_gen <uid> <usage>: prints the new key's fingerprint
    GNUPGHOME=$pk_gnupg gpg --batch --passphrase '' --quick-generate-key "$1" ed25519 "$2" never > /dev/null 2>&1
    GNUPGHOME=$pk_gnupg gpg --batch --with-colons --list-keys "$1" 2>/dev/null | awk -F: '$1 == "fpr" { print $10; exit }'
  }
  pk_fpr=$(pk_gen "DashPay Desktop Release Signing (test) <t@example.com>" cert)
  GNUPGHOME=$pk_gnupg gpg --batch --passphrase '' --quick-add-key "$pk_fpr" ed25519 sign 3y > /dev/null 2>&1
  pk_backup=$(pk_gen "DashPay Desktop Backup (test) <b@example.com>" sign)
  pk_certonly=$(pk_gen "Certify only (test) <c@example.com>" cert)
  pk_run() { # pk_run <name> <args...>: in a fresh tree $pk/<name>; sets $pk_rc; output in $pk/<name>.out
    local name=$1; shift
    pk_tree "$pk/$name"
    pk_rc=0
    GNUPGHOME=$pk_gnupg "$pk/$name/ci/release/pin-release-keys.sh" "$@" > "$pk/$name.out" 2>&1 || pk_rc=$?
  }
  pk_same_file() { cmp -s "$pk/$1/docs/release/$2" "$here/../../docs/release/$2"; }
  pk_same() { # pk_same <name>: nothing in the tree changed
    pk_same_file "$1" signing-identities.json && pk_same_file "$1" release-key.asc && pk_same_file "$1" release-backup-key.asc
  }
  pk_holds() { # pk_holds <name> <file> <fpr>: the file holds that key and only that primary key
    gpg --show-keys --with-colons "$pk/$1/docs/release/$2" 2>/dev/null | awk -F: '$1 == "pub" { n++ } END { exit n != 1 }' &&
      gpg --show-keys --with-colons "$pk/$1/docs/release/$2" 2>/dev/null | grep -q "^fpr:*$3:"
  }
  pk_run good --pgp-fpr "$pk_fpr" --pgp-backup-fpr "$pk_backup"
  check "pin-release-keys: pins the release key and the backup key, and leaves every other identity as it was" \
    '[[ $pk_rc -eq 0 ]] && pk_holds good release-key.asc "$pk_fpr" && pk_holds good release-backup-key.asc "$pk_backup" &&
     jq -e --arg p "$pk_fpr" --arg b "$pk_backup" --slurpfile old "$here/../../docs/release/signing-identities.json" \
       ".pgp_fingerprint == \$p and .pgp_backup_fingerprint == \$b and (del(.pgp_fingerprint, .pgp_backup_fingerprint) == (\$old[0] | del(.pgp_fingerprint, .pgp_backup_fingerprint)))" \
       "$pk/good/docs/release/signing-identities.json" > /dev/null && ! grep -q "PRIVATE KEY" "$pk/good/docs/release/release-key.asc" "$pk/good/docs/release/release-backup-key.asc"'
  if [[ $pk_rc -ne 0 ]]; then cat "$pk/good.out" >&2 || true; fi
  pk_run backuponly --pgp-backup-fpr "$pk_backup"
  check "pin-release-keys: --pgp-backup-fpr alone pins only the backup key" \
    '[[ $pk_rc -eq 0 ]] && pk_same_file backuponly release-key.asc && pk_holds backuponly release-backup-key.asc "$pk_backup" &&
     [[ "$(jq -r .pgp_backup_fingerprint "$pk/backuponly/docs/release/signing-identities.json")" == "$pk_backup" ]]'
  pk_run ci --pgp-fpr "$(jq -r .ci_pgp_fingerprint "$here/../../docs/release/signing-identities.json")"
  check "pin-release-keys: refuses CI's candidate PGP key as the release key" \
    '[[ $pk_rc -ne 0 ]] && pk_same ci && grep -q "is CI.s candidate key" "$pk/ci.out"'
  pk_run cibackup --pgp-fpr "$pk_fpr" --pgp-backup-fpr "$(jq -r .ci_pgp_fingerprint "$here/../../docs/release/signing-identities.json")"
  check "pin-release-keys: refuses CI's candidate PGP key as the backup key, and writes nothing, the release key included" \
    '[[ $pk_rc -ne 0 ]] && pk_same cibackup && grep -q "is CI.s candidate key" "$pk/cibackup.out"'
  pk_run samekey --pgp-fpr "$pk_fpr" --pgp-backup-fpr "$pk_fpr"
  check "pin-release-keys: refuses the release key as its own backup" \
    '[[ $pk_rc -ne 0 ]] && pk_same samekey && grep -q "a key of its own" "$pk/samekey.out"'
  pk_run certonly --pgp-backup-fpr "$pk_certonly"
  check "pin-release-keys: refuses a key that cannot sign" \
    '[[ $pk_rc -ne 0 ]] && pk_same certonly && grep -q "no usable signing key" "$pk/certonly.out"'
  pk_run none
  check "pin-release-keys: refuses a run that pins nothing" '[[ $pk_rc -ne 0 ]] && pk_same none'
  pk_run updaterpub --updater-pub "$pk/whatever.pub"
  check "pin-release-keys: no longer pins a minisign updater key (--updater-pub is gone)" \
    '[[ $pk_rc -ne 0 ]] && pk_same updaterpub && grep -q "unknown option: --updater-pub" "$pk/updaterpub.out"'
  GNUPGHOME=$pk_gnupg gpgconf --kill all 2>/dev/null || true
  rm -rf "$pk_gnupg"

  # Blocker #7: ci/release/fetch-unsigned.sh pins locally verified --tag-sha, verifies run + attestations + checksums before exposing files
  fu=$e2e/fetch-unsigned-test
  mkdir -p "$fu/bin"
  cat > "$fu/bin/gh" <<'FGH'
#!/usr/bin/env bash
set -euo pipefail
case "$1 ${2:-}" in
  "api repos/"*"/commits/"*)
    echo "${FU_REMOTE_SHA}"
    ;;
  "api repos/"*"/actions/runs/"*)
    printf '{"path":".github/workflows/release.yml","event":"push","head_branch":"%s","head_sha":"%s","head_repository":{"full_name":"o/r"},"conclusion":"success"}\n' \
      "${FU_RUN_BRANCH:-v0.1.0}" "${FU_RUN_SHA:-$FU_REMOTE_SHA}"
    ;;
  "run download")
    dest=
    prev=
    for a in "$@"; do
      [[ "$prev" == -D ]] && dest=$a
      prev=$a
    done
    cp "$FU_SRC_DIR"/* "$dest/"
    [[ -z "${FU_DROP_HIDDEN:-}" ]] || printf 'unattested-hidden\n' > "$dest/.sneaky"
    ;;
  "attestation verify")
    [[ -z "${FU_FAIL_ATTEST:-}" ]] || { echo "attestation mismatch" >&2; exit 1; }
    echo "ok $3"
    ;;
  *)
    echo "unexpected fake gh call: $*" >&2
    exit 1
    ;;
esac
FGH
  chmod +x "$fu/bin/gh"
  fu_sha=1111111111111111111111111111111111111111
  fu_moved=2222222222222222222222222222222222222222
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/unsigned" FU_REMOTE_SHA="$fu_sha" \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/out-ok" --sigs-dir "$fu/sigs-ok" > "$fu/ok.out" 2>&1 || fu_rc=$?
  check "Blocker #7: fetch-unsigned.sh verifies tag SHA, run metadata, attestations, and unsigned.SHA256SUMS" \
    '[[ $fu_rc -eq 0 && -f "$fu/out-ok/unsigned.SHA256SUMS" && -f "$fu/sigs-ok/unsigned.SHA256SUMS" ]]'
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/unsigned" FU_REMOTE_SHA="$fu_moved" \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/out-moved" --sigs-dir "$fu/sigs-moved" > "$fu/moved.out" 2>&1 || fu_rc=$?
  check "Blocker #7: fetch-unsigned.sh refuses moved remote tag before exposing any files" \
    '[[ $fu_rc -ne 0 && ! -d "$fu/out-moved" ]] && grep -q "tag moved" "$fu/moved.out"'
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/unsigned" FU_REMOTE_SHA="$fu_sha" FU_RUN_SHA="$fu_moved" \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/out-badrun" --sigs-dir "$fu/sigs-badrun" > "$fu/badrun.out" 2>&1 || fu_rc=$?
  check "Blocker #7: fetch-unsigned.sh refuses Actions run built from a different commit" \
    '[[ $fu_rc -ne 0 && ! -d "$fu/out-badrun" ]] && grep -q "expected locally verified" "$fu/badrun.out"'
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/unsigned" FU_REMOTE_SHA="$fu_sha" FU_FAIL_ATTEST=1 \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/out-badatt" --sigs-dir "$fu/sigs-badatt" > "$fu/badatt.out" 2>&1 || fu_rc=$?
  check "Blocker #7: fetch-unsigned.sh refuses attestation failure without exposing staged files" \
    '[[ $fu_rc -ne 0 && ! -d "$fu/out-badatt" ]]'

  # r4688012530: hidden file in downloaded artifacts is refused from the single inventory before writing anything
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/unsigned" FU_REMOTE_SHA="$fu_sha" FU_DROP_HIDDEN=1 \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/out-hidden" --sigs-dir "$fu/sigs-hidden" > "$fu/hidden.out" 2>&1 || fu_rc=$?
  check "r4688012530: fetch-unsigned.sh refuses hidden file in downloaded artifacts without copying anything" \
    '[[ $fu_rc -ne 0 && ! -d "$fu/out-hidden" && ! -d "$fu/sigs-hidden" ]] && grep -q "hidden file" "$fu/hidden.out"'

  # Safety: fetch-unsigned.sh refuses non-empty --unsigned-dir / --sigs-dir or symlinks, leaving existing files untouched
  mkdir -p "$fu/reused-unsigned"
  printf 'precious-user-file\n' > "$fu/reused-unsigned/keep-me.txt"
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/unsigned" FU_REMOTE_SHA="$fu_sha" \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/reused-unsigned" --sigs-dir "$fu/sigs-reused1" > "$fu/reused-u.out" 2>&1 || fu_rc=$?
  check "fetch-unsigned.sh refuses non-empty --unsigned-dir and leaves unrelated files untouched" \
    '[[ $fu_rc -ne 0 && "$(cat "$fu/reused-unsigned/keep-me.txt")" == "precious-user-file" && ! -d "$fu/sigs-reused1" ]] && grep -q "empty directory" "$fu/reused-u.out"'

  mkdir -p "$fu/reused-sigs"
  printf 'victim-original\n' > "$fu/victim.txt"
  ln -s "$fu/victim.txt" "$fu/reused-sigs/unsigned.SHA256SUMS"
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/unsigned" FU_REMOTE_SHA="$fu_sha" \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/out-reused2" --sigs-dir "$fu/reused-sigs" > "$fu/reused-s.out" 2>&1 || fu_rc=$?
  check "fetch-unsigned.sh refuses non-empty --sigs-dir with symlink and leaves target file untouched" \
    '[[ $fu_rc -ne 0 && "$(cat "$fu/victim.txt")" == "victim-original" && ! -d "$fu/out-reused2" ]] && grep -q "empty directory" "$fu/reused-s.out"'

  mkdir -p "$fu/sym-target"
  ln -s "$fu/sym-target" "$fu/sym-unsigned"
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/unsigned" FU_REMOTE_SHA="$fu_sha" \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/sym-unsigned" --sigs-dir "$fu/sigs-sym" > "$fu/sym-u.out" 2>&1 || fu_rc=$?
  check "fetch-unsigned.sh refuses symlink --unsigned-dir" \
    '[[ $fu_rc -ne 0 && -z "$(ls -A "$fu/sym-target")" ]] && grep -q "must not be a symlink" "$fu/sym-u.out"'

  # L3: fetch-unsigned.sh refuses group- or world-writable existing empty output dirs
  mkdir -p "$fu/gw-unsigned" "$fu/ww-sigs"
  chmod 775 "$fu/gw-unsigned"
  chmod 777 "$fu/ww-sigs"
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/unsigned" FU_REMOTE_SHA="$fu_sha" \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/gw-unsigned" --sigs-dir "$fu/sigs-gw" > "$fu/gw.out" 2>&1 || fu_rc=$?
  check "L3: fetch-unsigned.sh refuses group-writable existing --unsigned-dir" \
    '[[ $fu_rc -ne 0 && -z "$(ls -A "$fu/gw-unsigned")" ]] && grep -q "group- or world-writable" "$fu/gw.out"'
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/unsigned" FU_REMOTE_SHA="$fu_sha" \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/out-ww" --sigs-dir "$fu/ww-sigs" > "$fu/ww.out" 2>&1 || fu_rc=$?
  check "L3: fetch-unsigned.sh refuses world-writable existing --sigs-dir" \
    '[[ $fu_rc -ne 0 && ! -d "$fu/out-ww" ]] && grep -q "group- or world-writable" "$fu/ww.out"'

  # A stable tag whose macOS app CI signed: fetch-ci-macos.sh takes release.yml's macos-signed-<tag> in place of
  # sign-macos.sh, once the run, the attestation and the detached signature over the attested unsigned app all check out
  fc=$e2e/fetch-ci-macos
  fc_tar=dashpay-desktop-0.1.0-macos-ci-signed.tar
  fc_dmg=dashpay-desktop-0.1.0-macos-universal.dmg
  fc_app=dashpay-desktop-0.1.0-macos-universal.app.tar.gz
  fc_bundle() { # fc_bundle <name>: a macos-signed artifact as macos-sign packs it, in $fc/<name>/src (tree in $fc/<name>/tree)
    mkdir -p "$fc/$1/tree/dist" "$fc/$1/tree/feed" "$fc/$1/src"
    cp -R "$e2e/sigs/osx" "$fc/$1/tree/osx"
    cp "$e2e/work/$fc_dmg" "$fc/$1/tree/dist/"
    cp "$e2e/work/$fc_app" "$fc/$1/tree/feed/"
  }
  fc_pack() { COPYFILE_DISABLE=1 tar -cf "$fc/$1/src/$fc_tar" -C "$fc/$1/tree" osx dist feed; }
  fc_add() { # fc_add <name> <member name> <file>: appends a member under any name, as a hostile archive could
    python3 -I -c 'import sys, tarfile; tf = tarfile.open(sys.argv[1], "a:"); tf.add(sys.argv[3], arcname=sys.argv[2]); tf.close()' \
      "$fc/$1/src/$fc_tar" "$2" "$3"
  }
  fc_direct() { # fc_direct <name> <src name> [tag] [env...]: runs on the dirs already in $fc/<name>; sets $fc_rc
    local name=$1 src=$2 tag=${3:-v0.1.0}; shift 3 || shift $#
    fc_rc=0
    env PATH="$fu/bin:$PATH" FU_SRC_DIR="$fc/$src/src" FU_REMOTE_SHA="$fu_sha" "$@" \
      "$here/../release/fetch-ci-macos.sh" --tag "$tag" --tag-sha "$fu_sha" --run-id 555 --repo o/r \
      --unsigned-dir "$fc/$name/u" --sigs-dir "$fc/$name/s" --out-dir "$fc/$name/o" > "$fc/$name.out" 2>&1 || fc_rc=$?
  }
  fc_fresh() { # fc_fresh <name>: fresh copies of fetch-unsigned's output in $fc/<name>
    rm -rf "$fc/$1/u" "$fc/$1/s" "$fc/$1/o" && mkdir -p "$fc/$1"
    cp -R "$fu/out-ok" "$fc/$1/u" && cp -R "$fu/sigs-ok" "$fc/$1/s"
  }
  fc_run() { # fc_run <name> [tag] [env...]: sets $fc_rc; output in $fc/<name>.out
    local name=$1; shift
    fc_fresh "$name" && fc_direct "$name" "$name" "$@"
  }
  fc_none() { [[ ! -e "$fc/$1/s/osx" && ! -e "$fc/$1/o" ]]; }
  fc_bundle ok && fc_pack ok && fc_run ok
  check "fetch-ci-macos: a stable tag takes CI's detached signature, signed dmg and notarized app archive where sign-macos.sh would write them" \
    '[[ $fc_rc -eq 0 ]] && diff -qr "$e2e/sigs/osx" "$fc/ok/s/osx" && cmp -s "$fc/ok/o/dist/$fc_dmg" "$e2e/work/$fc_dmg" && cmp -s "$fc/ok/o/feed/$fc_app" "$e2e/work/$fc_app" && grep -q "fetch-ci-macos: done" "$fc/ok.out"'
  if [[ $fc_rc -ne 0 ]]; then cat "$fc/ok.out" >&2 || true; fi
  fc_run ok v0.1.0 FU_FAIL_ATTEST=1
  check "fetch-ci-macos: refuses an archive whose attestation fails, and writes nothing" \
    '[[ $fc_rc -ne 0 ]] && fc_none ok && grep -q "attestation mismatch" "$fc/ok.out"'
  fc_run ok v0.1.0 FU_RUN_SHA="$fu_moved"
  check "fetch-ci-macos: refuses a run that built another commit, and writes nothing" \
    '[[ $fc_rc -ne 0 ]] && fc_none ok && grep -q "built another commit" "$fc/ok.out"'
  fc_run ok v0.1.0-rc.1 FU_RUN_BRANCH=v0.1.0-rc.1
  check "fetch-ci-macos: takes only a stable tag" '[[ $fc_rc -ne 0 ]] && fc_none ok && grep -q "must be a stable vX.Y.Z" "$fc/ok.out"'
  fc_run ok && fc_first_rc=$fc_rc
  rm -rf "$fc/again" && cp -R "$fc/ok" "$fc/again"
  fc_direct again ok
  check "fetch-ci-macos: never writes over a macOS signature already made (sign-macos.sh, or a first fetch)" \
    '[[ $fc_first_rc -eq 0 && $fc_rc -ne 0 ]] && grep -q "already exists" "$fc/again.out" && cmp -s "$fc/again/o/dist/$fc_dmg" "$e2e/work/$fc_dmg"'
  fc_bundle swapped && cp "$e2e/unsigned/dashpay-desktop-0.1.0-macos-unsigned.tar.gz" "$fc/swapped/tree/feed/$fc_app" && fc_pack swapped && fc_run swapped
  check "fetch-ci-macos: refuses an app archive that is not the attested unsigned app with the detached signature" \
    '[[ $fc_rc -ne 0 ]] && fc_none swapped && grep -q "is not the attested unsigned app" "$fc/swapped.out"'
  fc_bundle extra && printf 'x\n' > "$fc/extra/tree/dist/dashpay-desktop-0.1.0-windows-x64-setup.exe" && fc_pack extra && fc_run extra
  check "fetch-ci-macos: refuses a file that is not the macOS signature, dmg or app archive" \
    '[[ $fc_rc -ne 0 ]] && fc_none extra && grep -q "unexpected file" "$fc/extra.out"'
  fc_bundle link && ln -s /etc/hosts "$fc/link/tree/osx/DashPay Desktop.app/evil-link" && fc_pack link && fc_run link
  check "fetch-ci-macos: refuses a link in the archive" \
    '[[ $fc_rc -ne 0 ]] && fc_none link && grep -q "not a regular file" "$fc/link.out"'
  fc_bundle two && cp "$fc/two/tree/dist/$fc_dmg" "$fc/two/src/$fc_dmg" && fc_pack two && fc_run two
  check "fetch-ci-macos: refuses an artifact that holds anything beside the one archive" \
    '[[ $fc_rc -ne 0 ]] && fc_none two && grep -q "must hold exactly" "$fc/two.out"'
  fc_bundle trav && fc_pack trav && fc_add trav "osx/DashPay Desktop.app/../../../escaped" "$e2e/work/$fc_dmg" && fc_run trav
  check "fetch-ci-macos: refuses a member path that leaves the archive, and writes nothing" \
    '[[ $fc_rc -ne 0 ]] && fc_none trav && grep -q "refusing path" "$fc/trav.out"'
  fc_bundle dup && fc_pack dup && fc_add dup "dist//$fc_dmg" "$e2e/unsigned/$fc_dmg" && fc_run dup
  check "fetch-ci-macos: refuses a file that is in the archive twice" \
    '[[ $fc_rc -ne 0 ]] && fc_none dup && grep -q "in the archive twice" "$fc/dup.out"'
  fc_bundle nomanifest && rm "$fc/nomanifest/tree/osx/DashPay Desktop.app/manifest.json" && fc_pack nomanifest && fc_run nomanifest
  check "fetch-ci-macos: refuses an archive without the detached signature's manifest" \
    '[[ $fc_rc -ne 0 ]] && fc_none nomanifest && grep -q "the archive lacks" "$fc/nomanifest.out"'
  fc_fresh changed
  printf 'x' >> "$fc/changed/u/dashpay-desktop-0.1.0-macos-unsigned.tar.gz"
  fc_direct changed ok
  check "fetch-ci-macos: refuses an unsigned app archive changed since fetch-unsigned.sh verified it" \
    '[[ $fc_rc -ne 0 ]] && fc_none changed && grep -q "changed since fetch-unsigned.sh verified it" "$fc/changed.out"'
  fc_fresh sums
  printf '%064d  extra\n' 0 >> "$fc/sums/s/unsigned.SHA256SUMS"
  fc_direct sums ok
  check "fetch-ci-macos: refuses a signatures directory whose unsigned.SHA256SUMS is not fetch-unsigned.sh's" \
    '[[ $fc_rc -ne 0 ]] && fc_none sums && grep -q "differs from" "$fc/sums.out"'

  # Signed release candidate: fetch-unsigned takes a vX.Y.Z-rc.N tag; sign-checksums signs 7 files without a feed
  fu_rc=0
  PATH="$fu/bin:$PATH" FU_SRC_DIR="$e2e/rc-unsigned" FU_REMOTE_SHA="$fu_sha" FU_RUN_BRANCH=v0.1.0-rc.1 \
    "$here/../release/fetch-unsigned.sh" --tag v0.1.0-rc.1 --tag-sha "$fu_sha" --run-id 555 --repo o/r \
    --unsigned-dir "$fu/rc-out" --sigs-dir "$fu/rc-sigs" > "$fu/rc.out" 2>&1 || fu_rc=$?
  check "signed RC: fetch-unsigned.sh fetches and verifies a candidate tag's unsigned build" \
    '[[ $fu_rc -eq 0 && -f "$fu/rc-out/dashpay-desktop-0.1.0-rc.1-macos-unsigned.tar.gz" && -f "$fu/rc-sigs/unsigned.SHA256SUMS" ]]'
  sc=$e2e/sign-checksums-rc
  mkdir -p "$sc/dist" "$sc/sigs"
  cp "$e2e/rc-unsigned/unsigned.SHA256SUMS" "$sc/sigs/"
  for s in linux-x86_64.AppImage linux-amd64.deb linux-x86_64.flatpak sbom-rust.cdx.json sbom-npm.cdx.json; do
    cp "$e2e/rc-unsigned/dashpay-desktop-0.1.0-rc.1-$s" "$sc/dist/"
  done
  cp "$e2e/work/dashpay-desktop-0.1.0-rc.1-macos-universal.dmg" "$sc/dist/"
  cp "$e2e/work/dashpay-desktop-0.1.0-windows-x64-setup.exe" "$sc/dist/dashpay-desktop-0.1.0-rc.1-windows-x64-setup.exe"
  sc_gpg=$(umask 077 && mktemp -d /tmp/dwsc.XXXXXX)
  sc_rc=0
  GNUPGHOME=$sc_gpg gpg --batch --passphrase '' --quick-generate-key "RC checksums test <rc@example.com>" ed25519 sign never > /dev/null 2>&1 &&
    sc_fpr=$(GNUPGHOME=$sc_gpg gpg --batch --with-colons --list-secret-keys | awk -F: '$1 == "fpr" { print $10; exit }') &&
    GNUPGHOME=$sc_gpg "$here/../release/sign-checksums.sh" --version 0.1.0-rc.1 --dist-dir "$sc/dist" \
      --sigs-dir "$sc/sigs" --gpg-key "$sc_fpr" > "$sc/out" 2>&1 || sc_rc=$?
  GNUPGHOME=$sc_gpg gpgconf --kill all > /dev/null 2>&1 || true
  rm -rf "$sc_gpg"
  check "signed RC: sign-checksums.sh signs SHA256SUMS over the 7 bundles and SBOMs, with no --feed-dir" \
    '[[ $sc_rc -eq 0 && $(wc -l < "$sc/sigs/SHA256SUMS") -eq 7 && -s "$sc/sigs/SHA256SUMS.asc" && -f "$sc/dist/SHA256SUMS.asc" ]] && ! grep -qE "latest.json|app.tar.gz" "$sc/sigs/SHA256SUMS" && (cd "$sc/dist" && sha256sum -c --quiet SHA256SUMS)'
  if [[ $sc_rc -ne 0 ]]; then cat "$sc/out" >&2 || true; fi
  # release-sign.yml: sign-checksums.sh signs with a passphrase-protected key and no terminal (--passphrase-fd);
  # ci-signing-keys.sh imports that key only when it is the pinned one, and its cleanup leaves nothing
  ck=$e2e/ci-keys
  mkdir -p "$ck/runner" "$ck/sigs"
  cp "$sc/sigs/unsigned.SHA256SUMS" "$ck/sigs/"
  ck_gen=$(umask 077 && mktemp -d /tmp/dwck.XXXXXX)
  GNUPGHOME=$ck_gen gpg --batch --pinentry-mode loopback --passphrase 'ci pass' --quick-generate-key "CI signing test <ci@example.com>" ed25519 sign never > /dev/null 2>&1
  ck_fpr=$(GNUPGHOME=$ck_gen gpg --batch --with-colons --list-secret-keys | awk -F: '$1 == "fpr" { print $10; exit }')
  ck_key=$(GNUPGHOME=$ck_gen gpg --batch --pinentry-mode loopback --passphrase 'ci pass' --armor --export-secret-keys "$ck_fpr" 2>/dev/null)
  GNUPGHOME=$ck_gen gpgconf --kill all > /dev/null 2>&1 || true
  rm -rf "$ck_gen"
  jq -n --arg f "$ck_fpr" --arg r "$e2e_fpr" '{schema: 1, pgp_fingerprint: $r, ci_pgp_fingerprint: $f}' > "$ck/ids.json"
  jq -n --arg f "$e2e_fpr" '{schema: 1, ci_pgp_fingerprint: $f}' > "$ck/ids-other.json"
  jq -n --arg f "$ck_fpr" '{schema: 1, pgp_fingerprint: $f}' > "$ck/ids-release-only.json"
  jq -n --arg f "$ck_fpr" '{schema: 1, pgp_fingerprint: ($f | ascii_downcase), ci_pgp_fingerprint: $f}' > "$ck/ids-same.json"
  echo '{"schema": 1, "ci_pgp_fingerprint": "REPLACE_WITH_40_HEX"}' > "$ck/ids-placeholder.json"
  ck_keys() { # ck_keys <cmd> [ids]: runs ci-signing-keys.sh as the workflow does; sets $ck_rc
    ck_rc=0
    RUNNER_TEMP="$ck/runner" GITHUB_ENV="$ck/env" RELEASE_PGP_PRIVATE_KEY="$ck_key" RELEASE_PGP_PASSPHRASE='ci pass' \
      STABLE_PGP_PRIVATE_KEY="$ck_key" STABLE_PGP_PASSPHRASE='ci pass' \
      "$here/../release/ci-signing-keys.sh" "$@" > "$ck/keys.out" 2>&1 || ck_rc=$?
  }
  : > "$ck/env"
  ck_keys pgp "$ck/ids-other.json"
  check "ci-signing-keys: refuses a PGP key that is not the pinned one" \
    '[[ $ck_rc -ne 0 && ! -s "$ck/env" ]] && grep -q "must hold exactly the pinned key" "$ck/keys.out"'
  ck_keys cleanup
  ck_keys pgp "$ck/ids-placeholder.json"
  check "ci-signing-keys: refuses while the fingerprint is a placeholder, before importing anything" \
    '[[ $ck_rc -ne 0 && ! -s "$ck/env" && ! -e "$ck/runner/dw-signing" ]] && grep -q "is not pinned" "$ck/keys.out"'
  ck_keys pgp "$ck/ids-release-only.json"
  check "ci-signing-keys: refuses a key pinned only as the release key, which CI must never hold" \
    '[[ $ck_rc -ne 0 && ! -s "$ck/env" && ! -e "$ck/runner/dw-signing" ]] && grep -q "ci_pgp_fingerprint is not pinned" "$ck/keys.out"'
  ck_keys pgp "$ck/ids-same.json"
  check "ci-signing-keys: refuses a CI key that is also pinned as the release key" \
    '[[ $ck_rc -ne 0 && ! -s "$ck/env" && ! -e "$ck/runner/dw-signing" ]] && grep -q "have a key each" "$ck/keys.out"'
  ck_keys cleanup
  ck_keys pgp "$ck/ids.json"
  ck_home=$(sed -n 's/^GNUPGHOME=//p' "$ck/env")
  check "ci-signing-keys: imports the pinned PGP key into a throwaway GNUPGHOME and exports it" \
    '[[ $ck_rc -eq 0 && "$ck_home" == /tmp/dwsign.* && -d "$ck_home" ]] && ! grep -qF "ci pass" "$ck/keys.out"'
  if [[ $ck_rc -ne 0 ]]; then cat "$ck/keys.out" >&2 || true; fi
  ck_sign() { # ck_sign <passphrase>: sign-checksums.sh as release-sign.yml runs it, with no agent cache; sets $ck_rc
    ck_rc=0
    GNUPGHOME=$ck_home gpgconf --kill gpg-agent > /dev/null 2>&1 || true
    rm -f "$ck/sigs/SHA256SUMS" "$ck/sigs/SHA256SUMS.asc"
    GNUPGHOME=$ck_home "$here/../release/sign-checksums.sh" --version 0.1.0-rc.1 --dist-dir "$sc/dist" \
      --sigs-dir "$ck/sigs" --gpg-key "$ck_fpr" --passphrase-fd 3 3<<<"$1" > "$ck/sign.out" 2>&1 < /dev/null || ck_rc=$?
  }
  ck_sign 'wrong pass'
  check "sign-checksums --passphrase-fd: a wrong passphrase fails without asking anyone" \
    '[[ $ck_rc -ne 0 && ! -s "$ck/sigs/SHA256SUMS.asc" ]]'
  ck_sign 'ci pass'
  check "sign-checksums --passphrase-fd: signs SHA256SUMS with the passphrase-protected key, no terminal" \
    '[[ $ck_rc -eq 0 && -s "$ck/sigs/SHA256SUMS.asc" ]] && grep -q "Good signature" "$ck/sign.out"'
  if [[ $ck_rc -ne 0 ]]; then cat "$ck/sign.out" >&2 || true; fi
  ck_keys cleanup
  : > "$ck/env"
  ck_keys stable-pgp "$ck/ids.json"
  check "ci-signing-keys stable-pgp: refuses a candidate's key in the stable key's place" \
    '[[ $ck_rc -ne 0 && ! -s "$ck/env" ]] && grep -q "STABLE_PGP_PRIVATE_KEY must hold exactly the pinned key" "$ck/keys.out"'
  ck_keys cleanup
  ck_keys stable-pgp "$ck/ids-same.json"
  check "ci-signing-keys stable-pgp: refuses one key pinned for both" \
    '[[ $ck_rc -ne 0 && ! -s "$ck/env" ]] && grep -q "have a key each" "$ck/keys.out"'
  ck_keys stable-pgp "$ck/ids-release-only.json"
  check "ci-signing-keys stable-pgp: imports the key pinned as pgp_fingerprint" \
    '[[ $ck_rc -eq 0 ]] && grep -q "^GNUPGHOME=/tmp/dwsign" "$ck/env" && ! grep -qF "ci pass" "$ck/keys.out"'
  ck_home=$(sed -n 's/^GNUPGHOME=//p' "$ck/env")
  ck_keys cleanup
  check "ci-signing-keys: cleanup removes the GNUPGHOME and the working directory" \
    '[[ $ck_rc -eq 0 && ! -e "$ck_home" && ! -e "$ck/runner/dw-signing" ]]'

  check "the stable minisign tooling is gone: no sign-updater.sh, no release-feed.sh" \
    '[[ ! -e "$here/../release/sign-updater.sh" && ! -e "$here/release-feed.sh" ]]'

  # L3: Local signing scripts re-verify unsigned inputs against unsigned.SHA256SUMS before signing
  l3=$e2e/l3-tamper
  mkdir -p "$l3/unsigned" "$l3/sigs" "$l3/dist" "$l3/feed" "$l3/out"
  cp "$e2e/unsigned"/* "$l3/unsigned/"
  cp "$e2e/unsigned/unsigned.SHA256SUMS" "$l3/sigs/unsigned.SHA256SUMS"
  cp "$e2e/unsigned"/* "$l3/dist/"
  cp "$e2e/work/dashpay-desktop-0.1.0-macos-universal.app.tar.gz" "$l3/feed/"
  printf 'tampered' >> "$l3/unsigned/dashpay-desktop-0.1.0-windows-x64-setup.exe"
  printf 'tampered' >> "$l3/dist/dashpay-desktop-0.1.0-linux-x86_64.AppImage"
  touch "$l3/dummy-mod" "$l3/dummy-key"
  sw_rc=0
  "$here/../release/sign-windows.sh" --version 0.1.0 --unsigned-dir "$l3/unsigned" --sigs-dir "$l3/sigs" --out-dir "$l3/out" \
    --pkcs11-module "$l3/dummy-mod" --pkcs11-cert "pkcs11:id=%01" --pkcs11-key "pkcs11:id=%01" > "$l3/sw.out" 2>&1 || sw_rc=$?
  check "L3: sign-windows.sh refuses unsigned .exe modified since fetch before invoking osslsigncode" \
    '[[ $sw_rc -ne 0 ]] && grep -q "changed since fetch" "$l3/sw.out"'
  # sign-windows.sh with a cloud-held key: a stand-in `java` signs as jsign would, with the test certificate
  js=$e2e/jsign
  mkdir -p "$js/bin" "$js/unsigned" "$js/sigs" "$js/out"
  cp "$e2e/unsigned/dashpay-desktop-0.1.0-windows-x64-setup.exe" "$e2e/unsigned/unsigned.SHA256SUMS" "$js/unsigned/"
  : > "$js/jsign.jar"
  cat > "$js/bin/java" <<JV
#!/usr/bin/env bash
printf '%s\n' "\$@" > "$js/java.args"
[[ "\${JS_TOKEN:-}" == test-token ]] || { echo "stand-in jsign: no token in the environment" >&2; exit 1; }
f="\${@: -1}"
ts=(-TSA-certs "$e2e/work/tsa.crt" -TSA-key "$e2e/work/tsa.key")
[[ -z "\${JS_NO_TIMESTAMP:-}" ]] || ts=()
osslsigncode sign -certs "$e2e/work/win.crt" -key "$e2e/work/win.key" -h sha256 "\${ts[@]}" -in "\$f" -out "\$f.signed" >/dev/null && mv "\$f.signed" "\$f"
JV
  chmod +x "$js/bin/java"
  js_args=(--version 0.1.0 --unsigned-dir "$js/unsigned" --sigs-dir "$js/sigs" --out-dir "$js/out"
    --jsign-jar "$js/jsign.jar" --jsign-storetype TRUSTEDSIGNING --jsign-keystore eus.codesigning.azure.net
    --jsign-alias account/profile --jsign-storepass-env JS_TOKEN --tsa http://timestamp.acs.microsoft.com)
  js_rc=0
  PATH="$js/bin:$PATH" JS_TOKEN=test-token "$here/../release/sign-windows.sh" "${js_args[@]}" --ca-file "$e2e/work/win-and-tsa.pem" > "$js/out.log" 2>&1 || js_rc=$?
  check "sign-windows --jsign-jar: signs through jsign, detaches the signature and re-attaches it to the same bytes" \
    '[[ $js_rc -eq 0 && -s "$js/sigs/win/dashpay-desktop-0.1.0-windows-x64-setup.exe.pem" && -s "$js/out/dist/dashpay-desktop-0.1.0-windows-x64-setup.exe" ]] && grep -q "sign-windows: done" "$js/out.log"'
  if [[ $js_rc -ne 0 ]]; then cat "$js/out.log" >&2 || true; fi
  js_rc=0
  rm -rf "$js/sigs/win" "$js/out"
  PATH="$js/bin:$PATH" JS_TOKEN=test-token JS_NO_TIMESTAMP=1 "$here/../release/sign-windows.sh" "${js_args[@]}" --ca-file "$e2e/work/win-and-tsa.pem" > "$js/nots.log" 2>&1 || js_rc=$?
  check "sign-windows: stops when the signature it made carries no verified timestamp, and leaves no signature to push" \
    '[[ $js_rc -ne 0 ]] && grep -q "no verified timestamp" "$js/nots.log" && ! grep -q "sign-windows: done" "$js/nots.log" && [[ -z "$(find "$js/sigs/win" "$js/out" -type f)" ]]'
  if [[ $js_rc -eq 0 ]] || ! grep -q "no verified timestamp" "$js/nots.log"; then cat "$js/nots.log" >&2 || true; fi
  check "sign-windows --jsign-jar: jsign gets the store, the alias and the timestamp server, and the token only by the name of its variable" \
    'grep -qx -- "env:JS_TOKEN" "$js/java.args" && ! grep -q "test-token" "$js/java.args" "$js/out.log" && grep -qx -- "TRUSTEDSIGNING" "$js/java.args" && grep -qx -- "account/profile" "$js/java.args" && grep -qx -- "http://timestamp.acs.microsoft.com" "$js/java.args"'
  js_rc=0
  rm -rf "$js/sigs/win" "$js/out"
  PATH="$js/bin:$PATH" "$here/../release/sign-windows.sh" "${js_args[@]}" > "$js/notoken.log" 2>&1 || js_rc=$?
  check "sign-windows --jsign-jar: refuses before signing when the token variable is unset" \
    '[[ $js_rc -ne 0 && ! -e "$js/sigs/win" ]] && grep -q "JS_TOKEN is empty or unset" "$js/notoken.log"'
  js_rc=0
  PATH="$js/bin:$PATH" JS_TOKEN=test-token "$here/../release/sign-windows.sh" "${js_args[@]}" --pkcs11-module "$l3/dummy-mod" > "$js/mixed.log" 2>&1 || js_rc=$?
  check "sign-windows: refuses the jsign and the PKCS#11 options together" \
    '[[ $js_rc -ne 0 && ! -e "$js/sigs/win" ]] && grep -q "two different key holders" "$js/mixed.log"'
  js_rc=0
  PATH="$js/bin:$PATH" JS_TOKEN=test-token "$here/../release/sign-windows.sh" "${js_args[@]}" --ca-file "$e2e/work/evil.crt" > "$js/badca.log" 2>&1 || js_rc=$?
  check "sign-windows --jsign-jar: fails when the signer does not chain to --ca-file" \
    '[[ $js_rc -ne 0 ]] && grep -qE "self[- ]signed|unable to get local issuer" "$js/badca.log"'

  mkdir -p "$l3/feed-latest"
  cp "$l3/feed"/* "$l3/feed-latest/" && printf '{}\n' > "$l3/feed-latest/latest.json"
  sc_rc=0
  "$here/../release/sign-checksums.sh" --version 0.1.0 --dist-dir "$l3/dist" --feed-dir "$l3/feed-latest" \
    --sigs-dir "$l3/sigs" --gpg-key "$e2e_fpr" > "$l3/sc-latest.out" 2>&1 || sc_rc=$?
  check "sign-checksums.sh refuses a stable feed dir that holds latest.json, before signing anything" \
    '[[ $sc_rc -ne 0 && ! -e "$l3/sigs/SHA256SUMS.asc" ]] && grep -q "carries no latest.json" "$l3/sc-latest.out"'
  sc_rc=0
  "$here/../release/sign-checksums.sh" --version 0.1.0 --dist-dir "$l3/dist" --feed-dir "$l3/feed" \
    --sigs-dir "$l3/sigs" --gpg-key "$e2e_fpr" > "$l3/sc.out" 2>&1 || sc_rc=$?
  check "L3: sign-checksums.sh refuses unchanged CI artifact modified since fetch before PGP signing" \
    '[[ $sc_rc -ne 0 ]] && grep -q "changed since fetch" "$l3/sc.out"'
  if [[ "$(uname -s)" == Darwin ]]; then
    printf 'tampered' >> "$l3/unsigned/dashpay-desktop-0.1.0-macos-unsigned.tar.gz"
    sm_rc=0
    "$here/../release/sign-macos.sh" --version 0.1.0 --unsigned-dir "$l3/unsigned" --sigs-dir "$l3/sigs" --out-dir "$l3/out" \
      --identity "Developer ID Application: Test" --notary-profile "test" > "$l3/sm.out" 2>&1 || sm_rc=$?
    check "L3: sign-macos.sh refuses macos-unsigned.tar.gz modified since fetch before invoking codesign" \
      '[[ $sm_rc -ne 0 ]] && grep -q "changed since fetch" "$l3/sm.out"'
  fi
fi

# --- r4688012522: verify .github/workflows/release.yml publish job maps DW_UPDATER_REQUIRED (and signing vars) on both prepare & publish steps
wiring_rc=0
python3 - "$here/../../.github/workflows/release.yml" > "$work/wiring.out" 2>&1 <<'PY' || wiring_rc=$?
import re, sys
from pathlib import Path

text = Path(sys.argv[1]).read_text()
m = re.search(r"(?m)^  publish:\n([\s\S]*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text)
assert m, "publish job not found in release.yml"
steps = re.split(r"(?m)^      - ", m.group(1))[1:]
want_steps = {
    "prepare": "ci/github/release-publish.sh prepare",
    "publish": "ci/github/release-publish.sh publish",
}
required_env = {
    "DW_ALLOW_UNSIGNED_STABLE": "${{ vars.DW_ALLOW_UNSIGNED_STABLE }}",
    "DW_SIGNING_REQUIRED": "${{ vars.DW_SIGNING_REQUIRED }}",
    "DW_UPDATER_REQUIRED": "${{ vars.DW_UPDATER_REQUIRED }}",
    "DW_SIGN_RC": "${{ vars.DW_SIGN_RC }}",
}
found = set()
for step in steps:
    for label, cmd in want_steps.items():
        if cmd in step:
            found.add(label)
            env_m = re.search(r"(?m)^        env:\n((?:          [^\n]*\n)+)", step)
            assert env_m, f"{label} step missing env block"
            env_map = {}
            for line in env_m.group(1).splitlines():
                line = line.strip()
                if not line or line.startswith("#"):
                    continue
                k, _, v = line.partition(":")
                env_map[k.strip()] = v.strip()
            for k, want_v in required_env.items():
                got_v = env_map.get(k)
                if got_v != want_v:
                    raise SystemExit(f"release.yml publish/{label} step env missing {k}: {want_v} (got {got_v!r})")
assert found == set(want_steps), f"did not find all release-publish.sh steps: {found}"
# A signed candidate: decide reads DW_SIGN_RC and outputs detached; every signing-input and wait step keys on it,
# and only signed_stable embeds the updater endpoint.
d = re.search(r"(?m)^  decide:\n([\s\S]*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text)
assert d and "DW_SIGN_RC: ${{ vars.DW_SIGN_RC }}" in d.group(1), "decide step does not pass DW_SIGN_RC"
assert "detached: ${{ steps.kind.outputs.detached }}" in d.group(1), "decide does not output detached"
gated = re.findall(r"if: \$\{\{ needs\.decide\.outputs\.(\w+) == 'true' \}\}", text)
assert gated and gated.count("detached") == 11 and gated.count("rc_feed") == 3 and set(gated) == {"detached", "rc_feed"}, \
    f"signing-input/wait steps (a stable tag's macos-sign steps included) must key on detached, the candidate feed's on rc_feed: {gated}"
upd = re.findall(r"DW_ENABLE_UPDATER: \$\{\{ needs\.decide\.outputs\.(\w+) == 'true'", text)
assert upd == ["signed_stable"] * 4, \
    f"DW_ENABLE_UPDATER must follow signed_stable on the macOS build and bundle, Windows and Linux: {upd}"
# The universal macOS app: each architecture compiles in its own macos-build job, and the macos job lipos the two
# and bundles them with the same config merges, without compiling.
mb = re.search(r"(?m)^  macos-build:\n([\s\S]*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text)
assert mb, "macos-build job not found"
assert "ci/github/tauri-build.sh --target \"$TARGET\" --no-bundle" in mb.group(1), "macos-build must compile without bundling"
assert re.findall(r"- target: (\S+)", mb.group(1)) == ["aarch64-apple-darwin", "x86_64-apple-darwin"], \
    "macos-build must build aarch64-apple-darwin and x86_64-apple-darwin"
assert "    if: ${{ needs.decide.outputs.build == 'true' && github.event_name != 'pull_request' }}\n" in mb.group(1)
mjob = re.search(r"(?m)^  macos:\n([\s\S]*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text).group(1)
assert "    needs: [decide, macos-build]\n" in mjob, "the macos job must need macos-build"
assert "ci/github/tauri-build.sh bundle --target universal-apple-darwin --bundles dmg" in mjob, \
    "the macos job must bundle the universal app"
for banned in ("--no-bundle", "pinned-sources", "rustup target add"):
    assert banned not in mjob, f"the macos job compiles nothing ({banned})"
for job in (mb.group(1), mjob):
    rc = re.findall(r"DW_RC_UPDATER: (.*)", job)
    assert rc == ["${{ needs.decide.outputs.rc_feed == 'true' && '1' || '0' }}"], f"DW_RC_UPDATER must follow rc_feed: {rc}"
# CI macOS signing of candidates: decide outputs sign_macos; macos-sign is the only job in release-signing, builds
# nothing, and replaces dist-macos; checksums waits for it and stops when it fails.
assert "DW_RC_MACOS_SIGNING: ${{ vars.DW_RC_MACOS_SIGNING }}" in d.group(1), "decide step does not pass DW_RC_MACOS_SIGNING"
assert "sign_macos: ${{ steps.kind.outputs.sign_macos }}" in d.group(1), "decide does not output sign_macos"
ms = re.search(r"(?m)^  macos-sign:\n([\s\S]*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text)
assert ms, "macos-sign job not found"
job = ms.group(1)
assert "    needs: [decide, macos]\n" in job, "macos-sign must need decide and macos"
assert "    if: ${{ needs.decide.outputs.sign_macos == 'true' && github.event_name == 'push' }}\n" in job, "macos-sign must key on sign_macos"
assert "    environment: release-signing\n" in job, "macos-sign must use the release-signing environment"
assert re.findall(r"(?m)^    environment:\s*(\S+)", text) == ["release-signing"] * 3, \
    "only macos-sign, dashpay-desktop-rc-feed and android-sign may use an environment in release.yml"
for banned in ("tauri-build", "pnpm", "rustup", "cargo", "npm ", "setup-node", "rust-cache", "pinned-sources"):
    assert banned not in job, f"macos-sign must build nothing and install nothing ({banned})"
assert "ci/release/sign-macos-dmg.sh --dmg \"$RUNNER_TEMP/dist/dashpay-desktop-$VERSION-macos-universal.dmg\"" in job
assert re.search(r"if: \$\{\{ needs\.decide\.outputs\.detached != 'true' \}\}\n\s+with:\n\s+name: macos-unsigned-dmg\n\s+path: \$\{\{ runner\.temp \}\}/dist\n", job), \
    "macos-sign must download a candidate's macos-unsigned-dmg"
assert re.search(r"if: \$\{\{ needs\.decide\.outputs\.detached != 'true' \}\}\n\s+with:\n\s+name: dist-macos\n\s+path: \$\{\{ runner\.temp \}\}/dist/\n\s+if-no-files-found: error\n", job), \
    "macos-sign must upload a candidate's signed dmg as dist-macos, and never a stable tag's"
mj = re.search(r"(?m)^  macos:\n([\s\S]*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text)
assert mj and "name: ${{ needs.decide.outputs.sign_macos == 'true' && needs.decide.outputs.detached != 'true' && 'macos-unsigned-dmg' || 'dist-macos' }}" in mj.group(1), \
    "the macos job must keep a candidate's unsigned dmg out of dist-*, and a stable tag's unsigned dmg in it"
# A stable tag (detached): macos-sign signs the unsigned .app archive in the detached form (sign-macos.sh), packs the
# detached signature, signed dmg and notarized app archive into one tar, and publish attests it with the unsigned inputs.
assert "DW_STABLE_MACOS_LOCAL: ${{ vars.DW_STABLE_MACOS_LOCAL }}" in d.group(1), "decide step does not pass DW_STABLE_MACOS_LOCAL"
assert re.search(r"if: \$\{\{ needs\.decide\.outputs\.detached == 'true' \}\}\n\s+with:\n\s+name: unsigned-macos-v\$\{\{ env\.VERSION \}\}\n\s+path: \$\{\{ runner\.temp \}\}/unsigned-macos\n", job), \
    "macos-sign must download a stable tag's unsigned .app archive"
ms_steps = re.split(r"(?m)^      - ", job)[1:]
def ms_step(needle):
    hits = [s for s in ms_steps if needle in s]
    assert len(hits) == 1, f"{needle!r} is in {len(hits)} macos-sign steps, expected 1"
    return hits[0]
stable_sign = ms_step("ci/release/sign-macos.sh --version \"$VERSION\" --unsigned-dir \"$in\"")
assert "if: ${{ needs.decide.outputs.detached == 'true' }}" in stable_sign, "the stable signing step must key on detached"
assert "if: ${{ needs.decide.outputs.detached != 'true' }}" in ms_step("ci/release/sign-macos-dmg.sh"), "the candidate signing step must not run on a stable tag"
assert [s for s in ms_steps if "secrets." in s] == [ms_step("ci-signing-keys.sh apple")], "only the import step may see the Apple secrets"
assert sorted(re.findall(r"secrets\.(\w+)", job)) == ["APPLE_API_KEY_P8", "APPLE_CERTIFICATE", "APPLE_CERTIFICATE_PASSWORD"], \
    "macos-sign sees the same three Apple secrets on a candidate and a stable tag"
assert ms_steps.index(ms_step("ci-signing-keys.sh apple")) < ms_steps.index(stable_sign) < ms_steps.index(ms_step("ci-signing-keys.sh cleanup"))
pack = ms_step("-macos-ci-signed.tar")
assert "if: ${{ needs.decide.outputs.detached == 'true' }}" in pack and '-C "$RUNNER_TEMP/ci-macos" osx dist feed' in pack
assert 'hdiutil attach "$SIGNED_DMG"' in ms_step("launch-macos-signed \"$RUNNER_TEMP/launch\""), "the launch check opens the dmg this run signed"
assert re.search(r"if: \$\{\{ needs\.decide\.outputs\.detached == 'true' \}\}\n\s+with:\n\s+name: macos-signed-v\$\{\{ env\.VERSION \}\}\n\s+path: \$\{\{ runner\.temp \}\}/macos-signed/\n\s+if-no-files-found: error\n", job), \
    "macos-sign must upload a stable tag's signed app as macos-signed-v<version>"
assert re.search(r"if: \$\{\{ needs\.decide\.outputs\.detached == 'true' && needs\.decide\.outputs\.sign_macos == 'true' \}\}\n\s+with:\n\s+name: macos-signed-v\$\{\{ env\.VERSION \}\}\n", m.group(1)), \
    "publish must download a stable tag's CI-signed macOS app"
assert 'cp "$RUNNER_TEMP/macos-signed/dashpay-desktop-$VERSION-macos-ci-signed.tar" "$RUNNER_TEMP/unsigned-attest/"' in m.group(1), \
    "publish must attest a stable tag's CI-signed macOS app with the unsigned inputs"
assert re.search(r"- name: Remove the keychain and the API key\n\s+if: always\(\)\n\s+run: ci/release/ci-signing-keys.sh cleanup\n", job), "macos-sign must always clean up its keys"
ck = re.search(r"(?m)^  checksums:\n([\s\S]*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text)
assert ck and "    needs: [decide, macos, macos-sign, windows, linux, flatpak, sbom, android, android-sign, ios]\n" in ck.group(1), \
    "checksums must need macos-sign and the phone jobs"
ck_if = re.search(r"(?m)^    if: \$\{\{ (.*) \}\}$", ck.group(1))
assert ck_if, "checksums has no if:"
ck_if = ck_if.group(1)
assert "failure()" not in ck_if.replace("!= 'failure'", "").replace("== 'failure'", ""), \
    "checksums names each job's result instead of failure(), which the flatpak job's failure trips"
for want in ("!cancelled()", "needs.decide.result == 'success'", "needs.macos.result == 'success'",
             "needs.windows.result == 'success'", "needs.linux.result == 'success'", "needs.sbom.result == 'success'",
             "needs.macos-sign.result != 'failure'",
             "(needs.decide.outputs.sign_macos != 'true' || needs.macos-sign.result == 'success')",
             "(needs.flatpak.result == 'success' || ((needs.flatpak.result == 'failure' || needs.flatpak.result == 'cancelled') && "
             "github.event_name == 'push' && needs.decide.outputs.publish == 'true' && needs.decide.outputs.stable_tag != 'true' && "
             "needs.decide.outputs.detached != 'true'))"):
    assert want in ck_if, f"checksums if: lacks {want}"
assert "flatpak_missing: ${{ steps.sums.outputs.flatpak_missing }}" in ck.group(1), "checksums must output flatpak_missing"
assert "merge-multiple: false" in ck.group(1) and \
    'python3 -I ci/github/release-checksums.py "$RUNNER_TEMP/artifacts" "$RUNNER_TEMP/release" "$VERSION"' in ck.group(1), \
    "checksums must validate each dist-* artifact separately before staging"
assert m.group(1).count("DW_FLATPAK_MISSING: ${{ needs.checksums.outputs.flatpak_missing == 'true' && '1' || '' }}\n") == 2, \
    "prepare and publish must both get DW_FLATPAK_MISSING"
# The phone builds: decide outputs mobile and sign_android; android and ios build without a secret; android-sign alone
# holds the candidate Android key, in release-signing, builds nothing, and passes its verdict through checksums.
assert "mobile: ${{ steps.kind.outputs.mobile }}" in d.group(1) and "sign_android: ${{ steps.kind.outputs.sign_android }}" in d.group(1)
def job_of(name):
    j = re.search(r"(?m)^  " + re.escape(name) + r":\n([\s\S]*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text)
    assert j, f"{name} job not found"
    return j.group(1)
for name in ("android", "ios"):
    b = job_of(name)
    assert "    if: ${{ needs.decide.outputs.mobile == 'true' && github.event_name != 'pull_request' }}\n" in b, f"{name} must key on mobile"
    assert "secrets." not in b and "environment:" not in b, f"{name} must hold no secret"
    assert "cache: 'false'" in b and "persist-credentials: false" in b
an, asg, io = job_of("android"), job_of("android-sign"), job_of("ios")
assert 'ci/github/android-sdk.sh "$RUNNER_TEMP/android-sdk" all >> "$GITHUB_ENV"' in an
assert 'ci/github/android-release-build.sh "$RUNNER_TEMP/android" "$VERSION"' in an
assert re.search(r"name: android-unsigned-apk\n\s+path: \$\{\{ runner\.temp \}\}/android/\n", an), "the unsigned APK stays out of dist-*"
assert 'ci/github/ios-release-build.sh "$RUNNER_TEMP/dist" "$VERSION"' in io
assert "    needs: [decide, android]\n" in asg
assert "    if: ${{ needs.decide.outputs.sign_android == 'true' && github.event_name == 'push' }}\n" in asg
assert "    environment: release-signing\n" in asg
for banned in ("tauri", "pnpm", "rustup", "cargo", "npm ", "setup-node", "pinned-sources", "gradlew", "apt-get", "pip", "brew"):
    assert banned not in asg, f"android-sign must build nothing ({banned})"
sign_steps = [st for st in re.split(r"(?m)^      - ", asg)[1:] if "secrets." in st]
assert len(sign_steps) == 1 and "ci/github/android-sign.sh" in sign_steps[0], "only the signing step may see the Android key"
assert sorted(re.findall(r"secrets\.(\w+)", asg)) == ["ANDROID_RC_KEYSTORE_B64", "ANDROID_RC_KEYSTORE_PASSWORD",
    "ANDROID_RC_KEY_ALIAS", "ANDROID_RC_KEY_PASSWORD"], "android-sign sees exactly the four ANDROID_RC_* secrets"
assert not [x for x in re.findall(r"secrets\.(\w+)", text.replace(asg, "")) if x.startswith("ANDROID_RC_")], "no other job may see the Android key"
assert asg.index("android-sdk.sh") < asg.index("secrets."), "the build tools come before the key"
assert re.search(r"if: \$\{\{ steps\.verify\.outputs\.signed == 'true' \}\}\n\s+with:\n\s+name: dist-android\n", asg), \
    "only a verified signed APK reaches dist-android"
assert asg.index("android-apk-check.sh") < asg.index("secrets."), "the unsigned APK is parsed before the key is in reach"
verify_step = [st for st in re.split(r"(?m)^      - ", asg)[1:] if "android-sign.sh verify" in st]
assert len(verify_step) == 1 and "secrets." not in verify_step[0], "the signed APK is verified without the key"
for k in ("android_missing: ${{ steps.sums.outputs.android_missing }}", "ios_missing: ${{ steps.sums.outputs.ios_missing }}",
          "android_cert_sha256: ${{ needs.android-sign.outputs.cert_sha256 }}"):
    assert k in ck.group(1), f"checksums must output {k}"
for k in ("DW_ANDROID_MISSING: ${{ needs.checksums.outputs.android_missing }}\n",
          "DW_ANDROID_CERT_SHA256: ${{ needs.checksums.outputs.android_cert_sha256 }}\n",
          "DW_IOS_MISSING: ${{ needs.checksums.outputs.ios_missing }}\n"):
    assert m.group(1).count(k) == 2, f"prepare and publish must both get {k.strip()}"
for want in ("needs.android", "needs.ios"):
    assert want not in ck_if, "a phone job never stops checksums"
# The candidate update feed: decide reads DW_RC_UPDATER and outputs rc_feed; every build embeds the candidate feed on
# it; macos-sign packs the notarized app; dashpay-desktop-rc-feed alone holds the candidate key, in release-signing,
# builds nothing, and gates publish, which hands its feed to release-publish.sh.
assert "DW_RC_UPDATER: ${{ vars.DW_RC_UPDATER }}" in d.group(1), "decide step does not pass DW_RC_UPDATER"
assert "rc_feed: ${{ steps.kind.outputs.rc_feed }}" in d.group(1), "decide does not output rc_feed"
rcu = re.findall(r"DW_RC_UPDATER: \$\{\{ needs\.decide\.outputs\.(\w+) == 'true' && '1' \|\| '0' \}\}", text)
assert rcu == ["rc_feed"] * 4, f"DW_RC_UPDATER must follow rc_feed on the macOS build and bundle, Windows and Linux: {rcu}"
assert "ci/release/pack-notarized-app.sh \"$RUNNER_TEMP/dist/dashpay-desktop-$VERSION-macos-universal.dmg\"" in job, "macos-sign must pack the notarized app"
assert re.search(r"name: dashpay-desktop-rc-feed-macos\n\s+path: \$\{\{ runner\.temp \}\}/rc-feed-macos/\n\s+if-no-files-found: error\n", job)
rf = re.search(r"(?m)^  dashpay-desktop-rc-feed:\n([\s\S]*?)(?=^  [A-Za-z0-9_-]+:\n|\Z)", text)
assert rf, "dashpay-desktop-rc-feed job not found"
feed_job = rf.group(1)
assert "    needs: [decide, macos-sign, windows, linux]\n" in feed_job
assert "    if: ${{ needs.decide.outputs.rc_feed == 'true' && github.event_name == 'push' }}\n" in feed_job
assert "    environment: release-signing\n" in feed_job
for banned in ("tauri-build", "pnpm", "rustup", "cargo", "npm ", "setup-node", "rust-cache", "pinned-sources", "apt-get", "pip", "brew"):
    assert banned not in feed_job, f"dashpay-desktop-rc-feed must build nothing and install nothing ({banned})"
feed_steps = re.split(r"(?m)^      - ", feed_job)[1:]
secret_steps = [st for st in feed_steps if "secrets." in st]
assert len(secret_steps) == 1 and "ci/release/sign-rc-feed.sh" in secret_steps[0], "only the signing step may see the candidate key"
assert sorted(re.findall(r"secrets\.(\w+)", feed_job)) == ["DASHPAY_DESKTOP_RC_UPDATER_KEY", "DASHPAY_DESKTOP_RC_UPDATER_KEY_PASSWORD"]
assert [m for m in re.findall(r"secrets\.(\w+)", text) if "RC_UPDATER" in m] == ["DASHPAY_DESKTOP_RC_UPDATER_KEY", "DASHPAY_DESKTOP_RC_UPDATER_KEY_PASSWORD"], \
    "no other job may see the candidate key"
assert "persist-credentials: false" in feed_job
assert '--out-dir "$RUNNER_TEMP/rc-feed" --repo dashpay/dashpay-desktop' in feed_job, \
    "candidate feed URLs must use the app's repository prefix"
assert re.search(r"name: dashpay-desktop-rc-feed-v\$\{\{ env\.VERSION \}\}\n\s+path: \$\{\{ runner\.temp \}\}/rc-feed/\n\s+if-no-files-found: error\n", feed_job)
assert "    needs: [decide, checksums, script-tests, script-tests-macos, dashpay-desktop-rc-feed]\n" in m.group(1), "publish must wait for the candidate feed"
assert "(needs.decide.outputs.rc_feed != 'true' || needs.dashpay-desktop-rc-feed.result == 'success')" in m.group(1), \
    "publish must stop when the candidate feed fails"
assert m.group(1).count("FEED: ${{ runner.temp }}/feed\n") == 2, "prepare and publish must both get the feed"
assert "group: release-publish-${{ needs.decide.outputs.rc_feed == 'true' && 'dashpay-desktop-rc-feed' || " in m.group(1), \
    "candidates with a feed must publish one at a time"
# A skipped ancestor (macos-sign) skips a job whose `if` has no status function: publish states its own.
# It names each job instead of failure(), which the flatpak job (an ancestor through checksums) would trip.
assert ("    if: ${{ !cancelled() && needs.decide.result == 'success' && needs.checksums.result == 'success' && "
        "needs.script-tests.result == 'success' && needs.script-tests-macos.result == 'success' && "
        "needs.dashpay-desktop-rc-feed.result != 'failure' && "
        "github.event_name == 'push'") in m.group(1), "publish must not be skipped when macos-sign is skipped"
PY
check "r4688012522: release.yml maps DW_UPDATER_REQUIRED, DW_SIGNING_REQUIRED, DW_ALLOW_UNSIGNED_STABLE and DW_SIGN_RC on prepare and publish, passes DW_SIGN_RC to decide, gates signing inputs on detached and the updater on signed_stable; macos-sign is the only release-signing job and gates checksums" \
  '[[ $wiring_rc -eq 0 ]]'
if [[ $wiring_rc -ne 0 ]]; then cat "$work/wiring.out" >&2; fi

# --- release-sign.yml: the installer's publisher is checked before any other key is used
order_rc=0
python3 - "$here/../../.github/workflows/release-sign.yml" > "$work/sign-order.out" 2>&1 <<'PY' || order_rc=$?
import sys
from pathlib import Path

text = Path(sys.argv[1]).read_text()
sign = text[text.index("\n  sign:\n"):text.index("\n  publish:\n")]
steps = sign.split("\n      - ")[1:]

def step(needle):
    hits = [i for i, s in enumerate(steps) if needle in s]
    assert len(hits) == 1, f"{needle!r} is in {len(hits)} steps of the sign job, expected 1"
    return hits[0]

pinned = step("ci/github/windows-verify-pinned.sh")
attach = step("ci/release/fetch-windows-signature.sh")
assert attach < pinned, "the publisher check must come after the signature is attached"
for after in ("ci-signing-keys.sh apple", "ci/release/sign-macos.sh", "ci-signing-keys.sh pgp", "ci/release/sign-checksums.sh"):
    assert pinned < step(after), f"the publisher check must come before {after}"
assert "if:" not in steps[attach] and "if:" not in steps[pinned], "the Windows steps must be unconditional"
assert "--leaf-hash" in steps[pinned] and "--signer-org" not in steps[pinned], "the YubiKey certificate is pinned by its leaf hash"
assert "--skip-chain-verify" not in text, "no workflow may pass the test-only skip flag"
# The Windows key stays on the YubiKey: the signing job holds no cloud signing identity and fetches no signer.
assert "id-token" not in sign, "the sign job must not be able to mint an OIDC token"
for word in ("azure", "jsign", "sign-windows.sh"):
    assert word not in sign.lower(), f"the sign job must not use {word}"
assert "secrets." not in sign.split("\n      - ")[0], "no secret may be set for the whole sign job"
for i, text_of_step in enumerate(steps):
    assert "secrets." not in text_of_step or i > pinned, "no secret may reach a step before the publisher check"
assert "continue-on-error" not in sign, "no step of the sign job may be allowed to fail"
assert "|| true" not in steps[pinned] and "|| :" not in steps[pinned], "the publisher check must be able to fail the job"
assert '[[ "$INPUT_WIN_REF" =~ ^[0-9a-f]{40}$ ]]' in sign, "windows_sig_ref must be a full commit hash"
assert "windows_sig_ref:" in text and text.split("windows_sig_ref:")[1].split("type:")[0].count("required: true") == 1, \
    "windows_sig_ref must be a required input"
PY
check "release-sign.yml: the YubiKey's Windows signature is required, attached and verified against its pin before the Apple and PGP keys are used, with no cloud signer" \
  '[[ $order_rc -eq 0 ]]'
if [[ $order_rc -ne 0 ]]; then cat "$work/sign-order.out" >&2; fi
stable_rc=0
python3 - "$here/../../.github/workflows/release-sign-stable.yml" > "$work/sign-stable.out" 2>&1 <<'PY' || stable_rc=$?
import re, sys
from pathlib import Path
text = Path(sys.argv[1]).read_text()
gate, sign, stage = (re.search(rf"(?m)^  {n}:\n([\s\S]*?)(?=^  [a-z]+:\n|\Z)", text).group(1) for n in ("gate", "sign", "stage"))
assert re.search(r"(?m)^on:\n  workflow_dispatch:\n", text) and "workflow_call" not in text and "pull_request" not in text
assert re.findall(r"(?m)^    environment:\s*(\S+)", text) == ["stable-signing"] and "environment: stable-signing" in sign
for job in (gate, stage):
    assert "secrets." not in job, "only the sign job may see the stable key"
for job in (gate,):
    assert "refs/heads/main" in job, "gate must refuse any ref but main"
    assert ": write" not in job and "id-token:" not in job, "gate must not write or mint OIDC tokens"
assert "refs/heads/main" in sign, "the signing job must refuse any ref but main"
assert "id-token: write" in sign and "secrets: inherit" not in text and "continue-on-error" not in text
sign_permissions = re.search(r"(?m)^    permissions:\n((?:      [^\n]+\n)+)", sign).group(1)
assert "id-token: write" in sign_permissions
assert not [line for line in sign_permissions.splitlines() if line.endswith(": write") and line.strip() != "id-token: write"], \
    "the sign job's only write permission must be id-token"
assert "id-token:" not in stage and "id-token:" not in gate, "only the sign job may mint OIDC tokens"
assert "    needs: gate\n" in sign and "    needs: sign\n" in stage
steps = sign.split("\n      - ")[1:]
def step(needle):
    hits = [i for i, st in enumerate(steps) if needle in st]
    assert len(hits) == 1, f"{needle!r} is in {len(hits)} steps of the sign job, expected 1"
    return hits[0]
key = step("ci-signing-keys.sh stable-pgp")
for before in ("ci/release/fetch-unsigned.sh", "ci/release/fetch-windows-signature.sh", "ci/release/sign-windows.sh", "ci/github/windows-verify-pinned.sh",
               "ci/release/stable-gate.sh"):
    assert step(before) < key, f"{before} must come before the key"
same = [i for i, st in enumerate(steps) if '"$now" == "$TAG_SHA"' in st]
assert len(same) == 2 and same[0] < step("ci/release/stable-gate.sh") and same[1] == key - 1, "the tag's commit is compared before the gate and right before the key"
assert '--sha "$TAG_SHA"' in steps[step("ci/release/stable-gate.sh")] and "now=" not in steps[0] and "GITHUB_ENV" not in "".join(l for i in same for l in steps[i].splitlines() if "TAG_SHA=" in l), "the commit is the approved one, never the tag's own"
assert "secrets." not in "".join(steps[:key]) + sign.split("\n      - ")[0], "no secret before the import step"
assert key < step("scripts/sign-stable-release.sh") < step("ci-signing-keys.sh cleanup")
assert "if: ${{ always() }}" in steps[step("ci-signing-keys.sh cleanup")]
assert sorted(set(re.findall(r"secrets\.(\w+)", text))) == ["STABLE_PGP_PASSPHRASE", "STABLE_PGP_PRIVATE_KEY"]
assert "azure/login@053f7285eb20bf5469ef084617b0b24d3cec53fc" in sign
assert "JSIGN_SHA256" in text and "--jsign-storetype TRUSTEDSIGNING" in sign
assert '[[ -z "$INPUT_WIN_REF" || "$INPUT_WIN_REF" =~ ^[0-9a-f]{40}$ ]]' in sign
assert "required: false" in text.split("windows_sig_ref:", 1)[1].split("type:", 1)[0]
run_name = re.search(r"(?m)^run-name: (.+)$", text).group(1)
assert "inputs.tag" in run_name and "inputs.tag_sha" in run_name and "inputs.release_run_id" in run_name
assert "Azure Artifact Signing" in run_name and "inputs.windows_sig_ref" in run_name
others = [p for p in Path(sys.argv[1]).parent.glob("*.yml") if p.name != "release-sign-stable.yml"]
assert not [p.name for p in others if "STABLE_PGP" in p.read_text() or "stable-signing" in p.read_text()], "no other workflow may reach the stable key"
PY
check "release-sign-stable.yml: main only, one keyed job, everything verified before the stable key, no other workflow reaches it" \
  '[[ $stable_rc -eq 0 ]]'
if [[ $stable_rc -ne 0 ]]; then cat "$work/sign-stable.out" >&2; fi
check "stable-gate.sh: its own tests pass" '"$here/../release/stable-gate-test.sh" > "$work/gate-test.out" 2>&1 || { cat "$work/gate-test.out" >&2; false; }'
# These suites each use their own throwaway repository and fake GitHub state. Start them together so the long
# promotion and ship checks share this job's runner instead of holding the other up.
set -m
"$here/../release/promotion-test.sh" < /dev/null > "$work/promotion-test.out" 2>&1 & promotion_pid=$!
child_pids[0]=$promotion_pid
"$here/../release/signed-files-test.sh" < /dev/null > "$work/signed-files-test.out" 2>&1 & signed_files_pid=$!
child_pids[1]=$signed_files_pid
"$here/../release/ship-test.sh" < /dev/null > "$work/ship-test.out" 2>&1 & ship_pid=$!
child_pids[2]=$ship_pid
set +m
if wait "$promotion_pid"; then promotion_status=0; else promotion_status=$?; fi
if wait "$signed_files_pid"; then signed_files_status=0; else signed_files_status=$?; fi
if wait "$ship_pid"; then ship_status=0; else ship_status=$?; fi
child_pids=()
check "from the signed files to Latest and back: promotion-test.sh passes" \
  '[[ $promotion_status -eq 0 ]] || { cat "$work/promotion-test.out" >&2; false; }'
check "the build's and the signed files, and the stand-in for github.com: signed-files-test.sh passes" \
  '[[ $signed_files_status -eq 0 ]] || { cat "$work/signed-files-test.out" >&2; false; }'
check "ship.sh: its own tests pass" \
  '[[ $ship_status -eq 0 ]] || { cat "$work/ship-test.out" >&2; false; }'
cat > "$work/flaky" <<'SH'
#!/usr/bin/env bash
echo x >> "$1"; [[ $(wc -l < "$1") -ge $2 ]] || exit 7
SH
chmod +x "$work/flaky"
check "retry.sh: a second attempt that works is a success, and the command is not run again" \
  'DW_RETRY_SECONDS=0 "$here/retry.sh" 3 "$work/flaky" "$work/tries-a" 2 2> /dev/null && [[ $(wc -l < "$work/tries-a") -eq 2 ]]'
check "retry.sh: gives up after N attempts, with the exit code of the last" \
  'rrc=0; DW_RETRY_SECONDS=0 "$here/retry.sh" 3 "$work/flaky" "$work/tries-b" 9 2> /dev/null || rrc=$?; [[ $rrc -eq 7 && $(wc -l < "$work/tries-b") -eq 3 ]]'
check "release-publish-signed.yml: signatures of a signing run are published under test, never through the route to Latest" \
  '[[ $(grep -cF "DW_UNDER_TEST: \${{ inputs.sign_run_id && '"'"'1'"'"' || '"'"''"'"' }}" "$here/../../.github/workflows/release-publish-signed.yml") -eq 2 ]] && grep -qF "Sign \$TAG at \$TAG_SHA for a pre-release, build \$BUILD_RUN, Windows signature " "$here/../../.github/workflows/release-publish-signed.yml" && grep -qF "inputs.windows_sig_ref ==" "$here/../../.github/workflows/release-sign-stable.yml" && grep -qF "Azure Artifact Signing" "$here/../../.github/workflows/release-sign-stable.yml"'
check "release-publish-signed.yml passes no test-only Windows flag to release-attach.sh" \
  '! grep -qE -- "--skip-win-chain-verify|--allow-non-darwin" "$here/../../.github/workflows/release-publish-signed.yml"'

# --- mobile-version.sh: a phone build's version code orders candidates, releases and dev builds
mv_code() { "$here/mobile-version.sh" code "$1" 2>/dev/null; }
check "mobile version code: rc.1 < rc.2 < rc.10 < the release < the next version's dev build and candidate" \
  '[[ $(mv_code 1.0.0-rc.1) -lt $(mv_code 1.0.0-rc.2) && $(mv_code 1.0.0-rc.2) -lt $(mv_code 1.0.0-rc.10) && $(mv_code 1.0.0-rc.10) -lt $(mv_code 1.0.0) && $(mv_code 1.0.0) -lt $(mv_code 1.0.1-dev.3.gabcdef0) && $(mv_code 1.0.1-dev.3.gabcdef0) -lt $(mv_code 1.0.1-rc.1) && $(mv_code 1.0.1) -lt $(mv_code 1.1.0-rc.1) && $(mv_code 1.99.99) -lt $(mv_code 2.0.0-rc.1) ]]'
check "mobile version code: the exact values, and at least 1 for a dry run" \
  '[[ "$(mv_code 1.0.0-rc.3) $(mv_code 1.0.0) $(mv_code 1.0.0-dev.57.g1a2b3c4) $(mv_code 0.0.0-rel8) $(mv_code 2.3.4-rc.12)" == "10000003 10000999 10000000 1 20304012" ]]'
check "mobile version code: refuses what would overflow its fields or Google Play's limit" \
  '! mv_code 1.100.0 && ! mv_code 1.0.100 && ! mv_code 1.0.0-rc.999 && ! mv_code 1.0.0-rc.0 && ! mv_code 210.0.0 && ! mv_code 1.0 && [[ $(mv_code 209.99.99) -eq 2099999999 ]]'
check "mobile short version: X.Y.Z" '[[ $("$here/mobile-version.sh" short 1.2.3-rc.4) == 1.2.3 ]]'

# --- release-version.sh
# In a tree of its own at 1.0.0, so that a version bump leaves these cases as they are.
mkdir -p "$work/version/ci/github" "$work/version/rust/crates/dw-app"
cp "$here/release-version.sh" "$work/version/ci/github/"
printf '{\n  "version": "1.0.0",\n}\n' > "$work/version/rust/crates/dw-app/tauri.conf.json"
v() { env -i PATH="$PATH" GITHUB_ENV="$work/env" "$@" "$work/version/ci/github/release-version.sh" > /dev/null 2>&1 && tail -1 "$work/env"; }
: > "$work/env"
check "version: main push" '[[ $(v GITHUB_REF_TYPE=branch GITHUB_SHA=1234567890 GITHUB_RUN_NUMBER=5) == "VERSION=1.0.0-dev.5.g1234567" ]]'
check "version: tag v1.0.0" '[[ $(v GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v1.0.0) == "VERSION=1.0.0" ]]'
check "version: dry-run tag" '[[ $(v GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v0.0.0-rel8) == "VERSION=0.0.0-rel8" ]]'
check "version: rc tag of the same version" '[[ $(v GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v1.0.0-rc.1) == "VERSION=1.0.0-rc.1" ]]'
check "version: rc tag of another version fails" '! v GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v0.4.0-rc.1 >/dev/null'
check "version: a tag that differs from tauri.conf.json fails" '! v GITHUB_REF_TYPE=tag GITHUB_REF_NAME=v9.9.9 >/dev/null'

exit $fail
