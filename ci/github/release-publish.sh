#!/usr/bin/env bash
# GitHub Actions (release.yml, publish job): turn a run's artifacts into GitHub releases.
#
#   ci/github/release-publish.sh classify  print main, tag or skip for this trigger (needs only the event and ref)
#   ci/github/release-publish.sh prepare   check what this run publishes, stage and copy the files
#   ci/github/release-publish.sh publish   create / update the releases
#
# Needs: DIST (the downloaded dist-* artifacts: five bundles, two SBOMs, SHA256SUMS, and optionally
# SHA256SUMS.asc on signed tag builds), VERSION (release-version.sh), GITHUB_EVENT_NAME, GITHUB_REF,
# GITHUB_SHA, GITHUB_REPOSITORY, GITHUB_RUN_NUMBER, GITHUB_RUN_ID, GITHUB_SERVER_URL, GH_TOKEN, and a
# checkout whose `origin/main` is fetched with full history.
# FEED (optional) holds the update files. On a signed stable release tag vX.Y.Z it is exactly the notarized macOS app
# archive (dashpay-desktop-<version>-macos-universal.app.tar.gz) and the owner-signed stable update manifest
# (stable-update.json, stable-update.json.asc; scripts/sign-stable-release.sh, docs/release/STABLE-UPDATES.md), which
# release-attach.sh verified; they are published with the release, as published releases are immutable. A stable
# release never carries latest.json (0.3.0 installs read it with a compromised key), and one is refused.
# A keyless release candidate vX.Y.Z-rc.N publishes its candidate feed (latest.json and the app archive), which must
# verify against the pinned candidate key (rust/crates/dw-app/dashpay-desktop-rc-updater.pub), and then also
# becomes candidate/latest.json on the branch `update-feed`, the candidate channel's fixed URL,
# unless that already offers a newer candidate (docs/release/updater.md). A feed on any other trigger is refused.
# Final vX.Y.Z tags fail closed by default: publishing is refused unless verified attached signatures
# are present (SHA256SUMS.asc, the macOS app archive and the stable update manifest, and signed-manifest.json from
# release-attach.sh with pinned identities and all 12 file hashes). Set DW_ALLOW_UNSIGNED_STABLE=1 only for an explicit unsigned override
# (DW_SIGNING_REQUIRED=1 still overrides that escape hatch); such a release is never Latest.
# Release candidates (-rc.N) are keyless unless DW_SIGN_RC=1 opts them in (docs/release/RC-SIGNING.md):
# then a pushed candidate is refused here (release.yml waits instead) and only release-publish-signed.yml
# publishes it, with SHA256SUMS.asc and a signed-manifest.json of 9 files (no updater feed on a candidate).
# DW_FLATPAK_MISSING=1 (release.yml: the flatpak job failed) lets a keyless release candidate or a push to main
# publish four bundles and two SBOMs, the Flatpak alone missing; the release notes then say so. A stable tag, a
# signed candidate and any other missing file are refused as before.
# Phone test builds (docs/release/MOBILE-CANDIDATES.md): a keyless release candidate may also carry
# dashpay-mobile-<version>-android-arm64.apk (signed by release.yml android-sign with CI's candidate Android key, whose
# certificate SHA-256 comes in DW_ANDROID_CERT_SHA256) with dashpay-mobile-<version>-android-sbom-gradle.cdx.json (the
# Maven libraries in it), and dashpay-mobile-<version>-ios-arm64.ipa (unsigned). Each one
# that is missing is named in DW_ANDROID_MISSING (unconfigured: no candidate key in CI; failed: its build or signing
# failed) or DW_IOS_MISSING=1, and the release notes say so. Both files are in SHA256SUMS and attested like the rest;
# the notes get an install section for testers. Any other trigger, a stable tag and a signed candidate refuse them.
# DW_UNDER_TEST=1 (release-publish-signed.yml, sign_run_id: a signed dispatch on a stable tag, nothing else) publishes
# vX.Y.Z as a pre-release with a notice on its page that it is under test. Only ci/release/promote.sh makes it Latest,
# once its own files are tested (docs/release/STABLE-SIGNING.md). It is never a full release or Latest before that:
#   1. a draft, created as a pre-release with make_latest=false in the one call;
#   2. the files are uploaded to the draft and GitHub's checksum of each is compared with signed-manifest.json;
#   3. one call publishes it, again as a pre-release with make_latest=false.
# Everything that can refuse runs in `prepare`, before anything is attested or written. A run that stopped half way is
# continued by running it again: a draft keeps the files that arrived whole, and a published release is only checked.
# OUT defaults to $DIST/../publish. DRY_RUN=1 runs the reads (release and tag lookups) and prints each
# write instead of doing it, so the logic can be run by hand against the real repository.
#
# What publishes (the only two cases; everything else exits before it touches anything: 3 for a tag
# that is not a release tag, 1 for the rest):
#   push to refs/heads/main      an immutable prerelease v<version>-dev.<run>+<short sha> with the run's
#                                files, and the rolling prerelease `continuous` with stable names;
#   push of a tag vX.Y.Z[-rc.N]  that tag's release: a full release for vX.Y.Z, a prerelease for -rc.N;
#                                notes from docs/release/<X.Y.Z>-notes.md when it exists. prepare and publish
#                                refuse a tag whose body would be over GitHub's 125,000 characters.
# A commit that is not on origin/main never publishes, whatever the trigger or the tag says.
#
# `continuous` is replaced as one generation, with the previous one kept until everything has worked:
#   0. read everything that decides what to write (release lookups, the tag, the asset list) before the
#      first write of the run; a failed read stops the script there. Recovery and rollback read again later;
#      a failure there stops the rest of that step, never a guess;
#   1. recover from an interrupted earlier run, in every run, also an older one that will then leave
#      `continuous` alone: leftover <name>.new / <name>.old assets, a canonical name missing, binaries that
#      don't match SHA256SUMS: finish or roll back, never delete the only copy. The transaction record
#      (asset txn.json: old and new commit, old and new notes, the new SHA256SUMS hash) then decides which
#      generation the assets are, and the tag and notes are set to match it;
#   2. upload txn.json, then every new file as <name>.new (a failure here changes nothing a user sees);
#   3. for each name, SHA256SUMS last: rename the old asset <name>.old, then the new one <name>;
#   4. move the tag and rewrite the notes;
#   5. only then delete the <name>.old assets and txn.json.
# A generation without the Flatpak (DW_FLATPAK_MISSING=1) retires the old one's: in step 3 it is renamed
# <name>.old just before SHA256SUMS, so a rollback restores it and step 5 deletes it. Recovery puts a missing
# Flatpak back from its .old only while the SHA256SUMS on the release lists it, and after a rollback deletes a
# Flatpak that the restored SHA256SUMS does not list (one a rolled-back generation added). Such a Flatpak counts
# as a leftover on its own, so a lost delete is finished by the next run.
# Any failure in 3 or 4, and SIGINT / SIGTERM (a cancelled run), roll the whole generation back: every
# canonical name is restored from its .old (a name the old generation lacked is deleted), the tag and the
# notes go back (also when the API call that failed had in fact taken effect), then txn.json goes. The end state is the old generation, complete.
# The Releases API is not atomic. While step 3 runs (a few seconds per asset, tens of seconds in all) a
# download of one name can fail for the two calls between its renames, and bundles can be the new build
# while SHA256SUMS is still the old one: check a download against the SHA256SUMS you fetch at the same
# time, and retry on a mismatch. A hard kill or an API outage during 2-5 can leave canonical names missing,
# mixed, or the tag and notes out of step with the assets, until the next run, whose step 1 repairs all of
# it (by hand: rename each <name>.old over the missing or new <name>, delete stray <name>.new and
# txn.json, set the tag and notes to the commit of the assets, or re-run the publish job). The tag moves
# after the assets and never backwards: if the current `continuous` commit is a descendant of this
# run's, the run publishes its immutable release and leaves `continuous` alone (after step 1). The immutable
# release is created after the reads of step 0 and before step 1, so a read failure in step 1 or later can
# follow that one creation, and nothing else.
#
# GitHub keeps one pending job per concurrency group and cancels the older pending one when another
# arrives. The workflow's group is per ref (main has one, each tag its own), so a tag's release is
# never dropped for a main push. Release candidates with a feed share one group instead
# (release-publish-dashpay-desktop-rc-feed), as each moves the one feed: a third such candidate
# reaching publish while one runs cancels the pending one, whose run must then be re-run by hand (safe:
# its release is created and the feed stays on the newest). On main a burst of pushes can cancel the pending publish of a middle
# commit (no immutable release for it), and builds finish out of order, so `continuous` can end one
# commit behind main until the next push publishes. It never goes backwards.
set -euo pipefail

mode=${1:?usage: $0 classify|prepare|publish}
event=${GITHUB_EVENT_NAME:?}
ref=${GITHUB_REF:?}

# --- what this trigger publishes ----------------------------------------------------------------
kind=skip
signed_dispatch=0
if [[ "$event" == push ]]; then
  if [[ "$ref" == refs/heads/main ]]; then
    kind=main
  elif [[ "$ref" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]]; then
    kind=tag
  fi
elif [[ "$event" == workflow_dispatch && "${DW_SIGNED_DISPATCH:-}" == 1 && "$ref" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$ ]]; then
  # Blocker #1: GitHub Actions preserves GITHUB_EVENT_NAME=workflow_dispatch over step env;
  # release-publish-signed.yml opts into this explicit signed-dispatch mode for vX.Y.Z and vX.Y.Z-rc.N tags.
  kind=tag
  signed_dispatch=1
fi
if [[ "$mode" == classify ]]; then echo "$kind"; exit 0; fi

: "${DIST:?set DIST}" "${VERSION:?set VERSION}" "${GITHUB_SHA:?}" "${GITHUB_REPOSITORY:?}"
repo=$GITHUB_REPOSITORY
feed_repo=dashpay/dashpay-desktop
sha=$GITHUB_SHA
out=${OUT:-$DIST/../publish}
dry=${DRY_RUN:-}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

die() { echo "release-publish: $*" >&2; exit 1; }
# A write: printed in a dry run, done otherwise.
w() { if [[ -n "$dry" ]]; then printf 'DRY-RUN:'; printf ' %q' "$@"; echo; else "$@"; fi; }

# A read of one thing that may legitimately be absent: returns 0 with the output in $PROBE_OUT, 44 on an
# HTTP 404, and ends the script on any other error (a rate limit or a 5xx is not "absent").
PROBE_OUT=
probe() {
  local err rc=0
  err=$(mktemp)
  PROBE_OUT=$("$@" 2>"$err") || rc=$?
  if ((rc == 0)); then rm -f "$err"; return 0; fi
  if grep -qiE 'HTTP 404' "$err"; then rm -f "$err"; return 44; fi
  cat "$err" >&2; rm -f "$err"
  die "failed: $*"
}
# The release of a tag, from one checked listing of every release (drafts included; gh release view's
# "not found" can hide a failed half of its lookup). Sets ROW to "tag<TAB>id<TAB>draft<TAB>assets", or empty.
ROW=
release_row() {
  local rows
  rows=$(gh api "repos/$repo/releases" --paginate --jq '.[]|[.tag_name,.id,.draft,(.assets|length)]|@tsv') ||
    die "cannot list the releases of $repo"
  ROW=$(awk -F'\t' -v t="$1" '$1==t{print; exit}' <<<"$rows")
}
# A release that exists must be complete: published, with every file. Returns 1 when there is none.
complete_release() {
  local tag=$1 want=$2 id draft n
  release_row "$tag"
  [[ -n "$ROW" ]] || return 1
  IFS=$'\t' read -r _ id draft n <<<"$ROW"
  local hint=
  [[ "$n" -lt $((want - 3)) || "$n" -gt $((want + 3)) || "$n" == "$want" ]] ||
    hint=" (a build with the Flatpak or a phone file over a release without it, or the reverse, never changes a published release; publish the next build instead)"
  [[ "$draft" == false && "$n" == "$want" ]] ||
    die "release $tag exists but is not complete (draft=$draft, assets=$n, want false/$want): finish or delete it by hand$hint"
}

# A tag that is not a release tag (a dry run such as v0.0.0-rel8) is skipped, not an error: exit 3.
if [[ "$kind" == skip && "$event" == push && "$ref" == refs/tags/* ]]; then
  echo "release-publish: $ref is not a release tag (vX.Y.Z[-rc.N]); nothing to publish" >&2
  exit 3
fi
[[ "$kind" != skip ]] || die "nothing to publish for $event on $ref (only a push to main or a tag vX.Y.Z[-rc.N])"
git rev-parse --verify -q refs/remotes/origin/main >/dev/null || die "origin/main is not fetched"
git merge-base --is-ancestor "$sha" refs/remotes/origin/main || die "$sha is not on origin/main: refusing to publish"

short=${sha:0:7}
files=("$DIST"/dashpay-desktop-"$VERSION"-*)
[[ -e "${files[0]}" && -f "$DIST/SHA256SUMS" ]] || die "no bundles or no SHA256SUMS in $DIST"
# The phone test builds: their own prefix, so the desktop counts above never see them.
mobile=()
for f in "$DIST"/dashpay-mobile-*; do [[ ! -e "$f" ]] || mobile+=("$f"); done
apk_name=dashpay-mobile-$VERSION-android-arm64.apk
apk_sbom=dashpay-mobile-$VERSION-android-sbom-gradle.cdx.json
ipa_name=dashpay-mobile-$VERSION-ios-arm64.ipa
has_apk=0 has_apk_sbom=0 has_ipa=0
for f in ${mobile[@]+"${mobile[@]}"}; do
  case "${f##*/}" in
    "$apk_name") has_apk=1 ;;
    "$apk_sbom") has_apk_sbom=1 ;;
    "$ipa_name") has_ipa=1 ;;
    *) die "${f##*/} in $DIST: the phone builds are $apk_name with $apk_sbom, and $ipa_name, only" ;;
  esac
done
((has_apk == has_apk_sbom)) || die "$apk_name and $apk_sbom come together or not at all"
flatpak_missing=0
if [[ ${#files[@]} -eq 6 && "${DW_FLATPAK_MISSING:-}" == 1 ]]; then
  for s in macos-universal.dmg windows-x64-setup.exe linux-x86_64.AppImage linux-amd64.deb sbom-rust.cdx.json sbom-npm.cdx.json; do
    [[ -f "$DIST/dashpay-desktop-$VERSION-$s" ]] ||
      die "6 files in $DIST without dashpay-desktop-$VERSION-$s: only the Flatpak may be missing"
  done
  awk '{print $2}' "$DIST/SHA256SUMS" | LC_ALL=C sort |
    cmp -s - <(for f in "${files[@]}" ${mobile[@]+"${mobile[@]}"}; do echo "${f##*/}"; done | LC_ALL=C sort) ||
    die "$DIST/SHA256SUMS does not list exactly the six files without the Flatpak (and the phone builds)"
  flatpak_missing=1
else
  [[ ${#files[@]} -eq 7 ]] || die "expected 5 bundles and 2 SBOMs in $DIST, found ${#files[@]}"
fi
android_missing=${DW_ANDROID_MISSING:-}
ios_missing=${DW_IOS_MISSING:-}
case "$android_missing" in "" | unconfigured | failed) ;; *) die "DW_ANDROID_MISSING=$android_missing: unconfigured, failed or empty" ;; esac
case "$ios_missing" in "" | 1) ;; *) die "DW_IOS_MISSING=$ios_missing: 1 or empty" ;; esac
((!has_apk)) || [[ -z "$android_missing" ]] || die "$apk_name is in $DIST but DW_ANDROID_MISSING=$android_missing says it is not"
((!has_ipa)) || [[ -z "$ios_missing" ]] || die "$ipa_name is in $DIST but DW_IOS_MISSING=1 says it is not"
android_cert=${DW_ANDROID_CERT_SHA256:-}
if ((has_apk)); then
  [[ "$android_cert" =~ ^[0-9a-f]{64}$ ]] ||
    die "$apk_name needs its signing certificate's SHA-256 in DW_ANDROID_CERT_SHA256 (64 lowercase hex digits) for the notes"
fi
phone=0
((!${#mobile[@]})) && [[ -z "$android_missing$ios_missing" ]] || phone=1
if ((${#mobile[@]})); then
  awk '{print $2}' "$DIST/SHA256SUMS" | LC_ALL=C sort |
    cmp -s - <(for f in "${files[@]}" "${mobile[@]}"; do echo "${f##*/}"; done | LC_ALL=C sort) ||
    die "$DIST/SHA256SUMS does not list exactly the desktop files and the phone builds"
fi
n_dist=$((${#files[@]} + ${#mobile[@]}))
flatpak_note="The Linux Flatpak is missing from this build: its CI job failed, so there is no .flatpak and SHA256SUMS lists the other six files."
verify_note="Attested by GitHub: \`gh attestation verify <file> --repo $repo\`. See docs/release/verifying.md."
# GitHub refuses a release body over this many characters (HTTP 422, "body is too long"): v1.0.0-rc.62 published nothing.
body_limit=125000
cont_prefix=dashpay-desktop-continuous

if [[ "$kind" == main ]]; then
  base=${VERSION%%-dev.*}
  [[ "$base" != "$VERSION" ]] || die "VERSION $VERSION is not a -dev version"
  tag="v$base-dev.${GITHUB_RUN_NUMBER:?}+$short"
else
  tag=${ref#refs/tags/}
fi
asc=()
if [[ -f "$DIST/SHA256SUMS.asc" ]]; then
  [[ -s "$DIST/SHA256SUMS.asc" ]] || die "$DIST/SHA256SUMS.asc is empty"
  [[ "$kind" == tag ]] || die "SHA256SUMS.asc on $ref: only a release tag publishes a PGP signature"
  asc=("$DIST/SHA256SUMS.asc")
fi
# 0 when the feed $1 names $VERSION and exactly this release's four platform downloads.
pins_release_urls() {
  jq -e --arg v "$VERSION" --arg p "https://github.com/$feed_repo/releases/download/$tag/" \
    '.version == $v
     and (.platforms | keys | sort) == ["darwin-aarch64-app","darwin-x86_64-app","linux-x86_64-appimage","windows-x86_64-nsis"]
     and .platforms["linux-x86_64-appimage"].url == ($p + "dashpay-desktop-" + $v + "-linux-x86_64.AppImage")
     and .platforms["windows-x86_64-nsis"].url == ($p + "dashpay-desktop-" + $v + "-windows-x64-setup.exe")
     and .platforms["darwin-aarch64-app"].url == ($p + "dashpay-desktop-" + $v + "-macos-universal.app.tar.gz")
     and .platforms["darwin-x86_64-app"].url == ($p + "dashpay-desktop-" + $v + "-macos-universal.app.tar.gz")' \
    "$1" > /dev/null
}
feed=()
if [[ -n "${FEED:-}" && -d "$FEED" ]]; then
  while IFS= read -r f; do feed+=("$f"); done < <(find "$FEED" -maxdepth 1 -type f | LC_ALL=C sort)
fi
rc_feed=0
rc_feed_branch=update-feed
rc_feed_path=candidate/latest.json
if ((${#feed[@]})); then
  if [[ "$kind" == tag && "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+-rc\.[0-9]+$ ]]; then
    ((!signed_dispatch)) && [[ "${DW_SIGN_RC:-}" != 1 ]] ||
      die "an update feed on $ref: a release candidate signed by the release signer publishes none"
    rc_feed=1
  fi
  [[ "$kind" == tag && ( "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ || $rc_feed == 1 ) ]] ||
    die "an update feed on $ref: only a stable release tag or a release candidate publishes one"
  if ((!rc_feed)); then
    [[ ! -e "$FEED/latest.json" ]] ||
      die "latest.json on stable $tag: a stable release never carries one (0.3.0 installs trust a compromised key for it; docs/release/STABLE-UPDATES.md)"
    [[ ${#feed[@]} -eq 3 && -f "$FEED/dashpay-desktop-$VERSION-macos-universal.app.tar.gz" &&
      -f "$FEED/stable-update.json" && -f "$FEED/stable-update.json.asc" ]] ||
      die "the stable feed must be dashpay-desktop-$VERSION-macos-universal.app.tar.gz, stable-update.json and stable-update.json.asc"
  else
    [[ ${#feed[@]} -eq 2 && -f "$FEED/latest.json" && -f "$FEED/dashpay-desktop-$VERSION-macos-universal.app.tar.gz" ]] ||
      die "the feed must be latest.json and dashpay-desktop-$VERSION-macos-universal.app.tar.gz"
    pins_release_urls "$FEED/latest.json" || die "$FEED/latest.json does not pin exact release URLs for $tag"
    python3 -I "$here/verify-minisign.py" --pubkey "$(cat "$here/../../rust/crates/dw-app/dashpay-desktop-rc-updater.pub")" \
      --distinct-from-tauri "$here/../../rust/crates/dw-app/tauri.conf.json" --latest-json "$FEED/latest.json" \
      --version "$VERSION" --files-dir "$DIST" --files-dir "$FEED" --repo "$feed_repo" >&2 ||
      die "$tag: the candidate feed does not verify against the pinned candidate updater key"
  fi
fi
# Decision 1: Final stable tags vX.Y.Z fail closed and always require verified attached signatures
# unless DW_ALLOW_UNSIGNED_STABLE=1 is explicitly set (and neither DW_SIGNING_REQUIRED=1 nor
# DW_SIGNED_DISPATCH=1 is set). A release candidate (-rc.N) requires them only on a signed dispatch or when
# DW_SIGN_RC=1 opted candidates in; main/continuous are never required to be signed.
require_signed=0
rc_tag=0
signed_n=12
stable_tag=0
if [[ "$kind" == tag && "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  stable_tag=1
  [[ ! -e "$DIST/latest.json" ]] ||
    die "latest.json in $DIST on stable $tag: a stable release never carries one (docs/release/STABLE-UPDATES.md)"
  if ((signed_dispatch)) || [[ "${DW_ALLOW_UNSIGNED_STABLE:-}" != 1 || "${DW_SIGNING_REQUIRED:-}" == 1 ]]; then
    require_signed=1
  fi
elif [[ "$kind" == tag ]]; then
  # A signed candidate has no macOS app archive and no stable update manifest: 9 files instead of 12.
  rc_tag=1
  signed_n=9
  if ((signed_dispatch)) || [[ "${DW_SIGN_RC:-}" == 1 ]]; then
    require_signed=1
  fi
fi
# The stable update files are verified only on the signed path (release-attach.sh, signed-manifest.json).
if ((stable_tag && ${#feed[@]} && !require_signed)); then
  die "$tag: update files on an unsigned stable release: the stable update manifest is published only with verified signatures"
fi
sha256_of() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum "$1" | awk '{print $1}'
  else
    shasum -a 256 "$1" | awk '{print $1}'
  fi
}
verify_signed_manifest() {
  local base_dir=$1 feed_dir=$2 manifest=$3
  jq -e --arg v "$VERSION" --argjson n "$signed_n" \
    '.schema == 1
     and .version == $v
     and (.pgp_fpr | type == "string" and test("^[0-9A-Fa-f]{40}$"))
     and (.apple_team_id | type == "string" and test("^[A-Z0-9]{10}$"))
     and (.windows_leaf_sha256 | type == "string" and test("^sha256:[0-9a-f]{64}$"))
     and (.files | type == "object" and length == $n)' \
    "$manifest" >/dev/null ||
    die "$tag: signed-manifest.json is missing required pinned identities (pgp_fpr/apple_team_id/windows_leaf_sha256) or $signed_n file hashes"
  local expected_all=(
    "SHA256SUMS"
    "SHA256SUMS.asc"
    "dashpay-desktop-$VERSION-linux-amd64.deb"
    "dashpay-desktop-$VERSION-linux-x86_64.AppImage"
    "dashpay-desktop-$VERSION-linux-x86_64.flatpak"
    "dashpay-desktop-$VERSION-macos-universal.dmg"
    "dashpay-desktop-$VERSION-sbom-npm.cdx.json"
    "dashpay-desktop-$VERSION-sbom-rust.cdx.json"
    "dashpay-desktop-$VERSION-windows-x64-setup.exe"
  )
  ((rc_tag)) || expected_all+=("dashpay-desktop-$VERSION-macos-universal.app.tar.gz" stable-update.json stable-update.json.asc)
  local fname want_h src got_h
  for fname in "${expected_all[@]}"; do
    want_h=$(jq -r --arg k "$fname" '.files[$k] // empty' "$manifest")
    [[ "$want_h" =~ ^[0-9a-f]{64}$ ]] || die "$tag: signed-manifest.json missing valid sha256 for $fname"
    if [[ -f "$base_dir/$fname" ]]; then
      src="$base_dir/$fname"
    elif [[ -n "$feed_dir" && -f "$feed_dir/$fname" ]]; then
      src="$feed_dir/$fname"
    else
      die "$tag: missing file $fname listed in signed-manifest.json"
    fi
    got_h=$(sha256_of "$src")
    [[ "$got_h" == "$want_h" ]] ||
      die "$tag: signed-manifest.json hash mismatch for $fname (got $got_h, expected $want_h; re-run ci/github/release-attach.sh)"
  done
}
if [[ "$kind" == tag && "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ && "${DW_UPDATER_REQUIRED:-}" == 1 ]] && ((!${#feed[@]})); then
  die "$tag: DW_UPDATER_REQUIRED=1 is set but no update files (the macOS app archive and the stable update manifest) were provided"
fi
if ((require_signed)); then
  missing_sigs=()
  ((${#asc[@]})) || missing_sigs+=("SHA256SUMS.asc")
  ((rc_tag || ${#feed[@]})) || missing_sigs+=("update files (macOS app archive and stable update manifest, from release-attach.sh)")
  manifest=${SIGNED_MANIFEST:-$DIST/../signed-manifest.json}
  [[ -f "$manifest" ]] || missing_sigs+=("attached macOS/Windows signatures (signed-manifest.json from release-attach.sh)")
  if ((${#missing_sigs[@]})); then
    missing_str=$(IFS=', '; echo "${missing_sigs[*]}")
    if ((rc_tag)); then
      die "$tag requires attached signatures (a signed dispatch, or DW_SIGN_RC=1 opted candidates in), missing: $missing_str (sign locally and run release-publish-signed.yml; see docs/release/RC-SIGNING.md)"
    fi
    die "$tag requires attached signatures (stable tags fail closed; set DW_ALLOW_UNSIGNED_STABLE=1 only for an explicit unsigned override), missing: $missing_str (sign locally and run ci/github/release-attach.sh; see docs/release/SIGNING.md)"
  fi
  verify_signed_manifest "$DIST" "${FEED:-}" "$manifest"
fi
if ((phone)); then
  if [[ "$kind" != tag ]] || ((!rc_tag || require_signed)); then
    die "$ref: phone test builds (and DW_ANDROID_MISSING / DW_IOS_MISSING) belong to a keyless release candidate only"
  fi
  [[ "$android_missing" != unconfigured ]] ||
    echo "::warning::$tag publishes no Android APK: the candidate signing key is not configured (ANDROID_RC_* secrets in the release-signing environment; docs/release/MOBILE-CANDIDATES.md)"
  [[ "$android_missing" != failed ]] || echo "::warning::$tag publishes no Android APK: its build or signing job failed"
  [[ -z "$ios_missing" ]] || echo "::warning::$tag publishes no iOS IPA: its build job failed"
fi
if ((flatpak_missing)); then
  [[ "$kind" == main ]] || ((rc_tag && !require_signed)) ||
    die "$tag: the Flatpak is missing; only a keyless release candidate or main publishes without it (a stable tag or a signed candidate needs all seven files)"
  echo "::warning::$tag publishes without the Linux Flatpak (its job failed): SHA256SUMS lists the other six files, and the release notes say so"
fi
under_test=0
if [[ "${DW_UNDER_TEST:-}" == 1 ]]; then
  ((stable_tag && signed_dispatch && require_signed)) || die "DW_UNDER_TEST=1 is for a signed dispatch on a stable tag, not $event on $ref"
  under_test=1
fi
run_url=${GITHUB_SERVER_URL:-https://github.com}/$repo/actions/runs/${GITHUB_RUN_ID:-0}

# 0 when version $1 replaces the candidate feed's version $2: newer by semver precedence, or $2 unreadable.
replaces_feed() {
  python3 -I - "$1" "$2" <<'PY'
import re, sys

def key(v):
    m = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?", v)
    if not m:
        return None
    pre = m.group(4)
    ids = (1,) if pre is None else (0,) + tuple((0, int(p), "") if p.isdigit() else (1, 0, p) for p in pre.split("."))
    return tuple(int(x) for x in m.group(1, 2, 3)), ids

new, current = key(sys.argv[1]), key(sys.argv[2])
sys.exit(0 if new is not None and (current is None or new > current) else 1)
PY
}
# The latest.json the candidate's existing release $1 (an id) publishes, saved to $2 (named latest.json: an
# upload names the asset after the file). A re-run rebuilds and re-signs
# the downloads, but the release keeps its first files: only its own latest.json matches them.
published_rc_feed() {
  local aid
  aid=$(gh api "repos/$repo/releases/$1/assets" --paginate --jq '.[]|select(.name=="latest.json")|.id') ||
    die "$tag: cannot list the assets of the existing release"
  [[ "$aid" =~ ^[0-9]+$ ]] || die "$tag: the existing release has no single latest.json"
  gh api -H 'Accept: application/octet-stream' "repos/$repo/releases/assets/$aid" > "$2" ||
    die "$tag: cannot read the existing release's latest.json"
  pins_release_urls "$2" || die "$tag: the existing release's latest.json does not pin exact release URLs for $tag"
}
# The candidate channel's fixed URL: candidate/latest.json on the branch update-feed, from the candidate feed $1.
# Never moves back. The branch exists already (docs/release/updater.md); a missing one is an error, not a reason to
# create it. The write names the blob it replaces, so a feed that changed since the read is refused, not overwritten.
feed_branch_exists() {
  gh api "repos/$repo/git/ref/heads/$rc_feed_branch" --jq .object.sha > /dev/null ||
    die "cannot read the branch $rc_feed_branch, which serves the candidate feed (docs/release/updater.md)"
}
publish_rc_feed() {
  local src=$1 rc=0 have blob="" current="" body
  feed_branch_exists
  probe gh api "repos/$repo/contents/$rc_feed_path?ref=$rc_feed_branch" --jq '[.sha,(.content|gsub("\n";""))]|@tsv' || rc=$?
  if ((rc == 0)); then
    IFS=$'\t' read -r blob have <<<"$PROBE_OUT"
    [[ "$blob" =~ ^[0-9a-f]{40}$ ]] || die "cannot read the current candidate feed on $rc_feed_branch"
    current=$(base64 --decode <<<"$have" 2>/dev/null | jq -r '.version // empty' 2>/dev/null || true)
    if ! replaces_feed "$VERSION" "$current"; then
      echo "release-publish: $rc_feed_branch already offers $current; leaving it (it never moves back to $VERSION)"
      return 0
    fi
  fi
  body=$(mktemp)
  jq -n --rawfile feed "$src" --arg message "Offer $VERSION" --arg branch "$rc_feed_branch" --arg sha "$blob" \
    '{message: $message, branch: $branch, content: ($feed | @base64)} + (if $sha == "" then {} else {sha: $sha} end)' > "$body"
  w gh api -X PUT "repos/$repo/contents/$rc_feed_path" --input "$body" --silent
  rm -f "$body"
  echo "release-publish: $rc_feed_branch now offers $VERSION (was ${current:-none})"
}

# The candidate's phone section, for testers: what each file is, how to install it, and what is missing.
phone_notes() {
  local base="https://github.com/$repo/releases/download/$tag"
  printf '\n## Phone test builds\n\n'
  echo "Test builds of DashPay for Android and iOS, for testers only: a release candidate, not reviewed for real funds. Like the desktop app it opens mainnet unless you choose testnet when you set it up (or later in Settings): use testnet, or only amounts you can afford to lose, and keep your recovery phrase written down. Check a download against SHA256SUMS, or with \`gh attestation verify <file> --repo $repo\`. More: docs/release/MOBILE-CANDIDATES.md."
  echo
  if ((has_apk)); then
    echo "- **Android** ([$apk_name]($base/$apk_name)): 64-bit ARM phones, Android 10 or later. Open the file on the phone and allow your browser or file manager to install unknown apps (or \`adb install -r $apk_name\`). It is signed with the candidate key, certificate SHA-256 \`$android_cert\`: every candidate is, so a later one installs over this one and keeps your wallet. Do not uninstall to update: uninstalling deletes the wallet."
  elif [[ "$android_missing" == unconfigured ]]; then
    echo "- **Android**: no APK in this candidate. The candidate signing key is not configured in CI yet, and an APK signed with any other key could not be updated in place."
  elif [[ "$android_missing" == failed ]]; then
    echo "- **Android**: no APK in this candidate: its build or signing job failed."
  fi
  local ios="- **iOS**: iPhone and iPad, iOS 18 or later. Install it with TestFlight, Apple's app for test versions: open https://testflight.apple.com/join/paJDbEfq on the device. TestFlight also brings you the next versions and keeps your wallet; this one can arrive there some hours after this page. Do not delete the app to update: deleting it deletes the wallet. The project has tested it on the iOS simulator only, so report what looks wrong."
  if ((has_ipa)); then
    echo "$ios To sign it yourself instead, use the **unsigned** [$ipa_name]($base/$ipa_name)."
  elif [[ -n "$ios_missing" ]]; then
    echo "$ios There is no IPA in this candidate: its build job failed."
  fi
}

# The notes file $1 as a stable release shows it. A stable release is cut from the very commit of a published candidate
# (ci/release/stable-gate.sh), so the one file holds both wordings, each marker alone on its line:
#   <!-- candidate -->  ...  <!-- /candidate -->   shown on a candidate, dropped from a stable release
#   <!-- stable         ...  /stable -->           a comment on a candidate, shown on a stable release
# A marker that is not closed, or not opened, fails: half a page of notes must not go missing silently.
stable_notes() {
  awk '
    function bad(why) { print "release-publish: " FILENAME ":" FNR ": " why > "/dev/stderr"; failed = 1; exit 1 }
    /^<!-- candidate -->$/ { if (in_block != "") bad("a marker inside a " in_block " block"); in_block = "candidate"; next }
    /^<!-- \/candidate -->$/ { if (in_block != "candidate") bad("no open candidate block"); in_block = ""; next }
    /^<!-- stable$/ { if (in_block != "") bad("a marker inside a " in_block " block"); in_block = "stable"; next }
    /^\/stable -->$/ { if (in_block != "stable") bad("no open stable block"); in_block = ""; next }
    in_block != "candidate" { print }
    END { if (!failed && in_block != "") bad("the " in_block " block is not closed") }
  ' "$1"
}

# What merged since the candidate or stable release before this candidate, one line per feature or fix and a count of the
# rest, so that a candidate can go out before its notes file is up to date. Collapsed, so that the notes and the download
# table stay at the top of the page. Nothing without an earlier one.
changes_since() {
  local prev subjects shown n
  prev=$(git tag --merged "$sha^" --sort=-creatordate 2>/dev/null | grep -E '^v[0-9]+\.[0-9]+\.[0-9]+(-rc\.[0-9]+)?$' | head -n 1 || true)
  [[ -n "$prev" ]] || return 0
  subjects=$(git log --first-parent --format=%s "$prev..$sha" | tr '\r' ' ' | sed -E 's/^merge: //')
  shown=$(grep -E '^(feat|fix|perf|revert)(\([^)]*\))?!?: ' <<<"$subjects" | sort -s -t: -k1,1 | head -n 150 || true)
  n=$(($(grep -c . <<<"$subjects" || true) - $(grep -c . <<<"$shown" || true)))
  printf '<details>\n<summary><strong>Changes since %s</strong></summary>\n\n' "$prev"
  # A pull request's title is its author's text: it is no markup here, and mentions nobody. Only a
  # zero-width space (8203) stops GitHub's mentions and math.
  [[ -z "$shown" ]] || sed -E 's/&/\&amp;/g; s/[][<>`!*_~\]/\\&/g; s/@/@\&#8203;/g; s/[$]/\&#8203;$\&#8203;/g; s/^/- /' <<<"$shown"
  ((n == 0)) || printf -- '- and %s more\n' "$n"
  printf '\n[Every commit](https://github.com/%s/compare/%s...%s)\n\n</details>\n' "$repo" "$prev" "$tag"
}

# A tag's release body: a candidate's changes, its notes file (or one line), then the Flatpak line and the phone section
# when this build has them.
# A version under test starts with the notice that it is one.
tag_body() {
  local list text
  if [[ "$tag" == *-rc.* ]]; then
    list=$(changes_since) || return 1
    text=$(release_text) || return 1
    # A page that would be too long goes without the list: it must not cost the release. Where the shell counts bytes, this
    # errs on the safe side.
    if [[ -n "$list" ]] && ((${#list} + ${#text} + 3 <= body_limit)); then printf '%s\n\n' "$list"; fi
    printf '%s\n' "$text"
  elif ((under_test)); then
    release_text | python3 -I "$here/../release/release-page.py" under-test "$tag"
  else
    release_text
  fi
}
release_text() {
  local v=${tag#v} src
  src="$here/../../docs/release/${v%%-*}-notes.md"
  if [[ ! -f "$src" ]]; then
    echo "Release $tag. $verify_note"
  elif [[ "$tag" == *-rc.* ]]; then
    cat "$src"
  else
    stable_notes "$src" || return 1
  fi
  if ((flatpak_missing)); then printf '\n%s\n' "$flatpak_note"; fi
  if ((phone)); then phone_notes; fi
}

# Refuse a tag whose release body GitHub would refuse, before anything is attested or created.
body_fits() {
  local v=${tag#v} n
  n=$(tag_body | python3 -I -c 'import sys; print(len(sys.stdin.buffer.read().decode("utf-8")))') ||
    die "$tag: cannot measure the release body"
  ((n <= body_limit)) ||
    die "$tag: the release body (docs/release/${v%%-*}-notes.md and the sections this build adds) is $n characters, over GitHub's limit of $body_limit; move older entries out of the notes file"
}

# The assets of release $1 as "id<TAB>name<TAB>sha256 or none", without uploads that did not finish.
whole_assets() {
  gh api "repos/$repo/releases/$1/assets" --paginate --jq '.[] | select(.state == "uploaded") | [.id, .name, ((.digest // "none") | ltrimstr("sha256:"))] | @tsv' ||
    die "$tag: cannot list the assets of release $1"
}
# Is release $1 exactly the files of signed-manifest.json? Prints what is not.
differs_from_manifest() {
  diff <(whole_assets "$1" | cut -f2,3 | LC_ALL=C sort) <(jq -r '.files | to_entries[] | [.key, .value] | @tsv' "$manifest" | LC_ALL=C sort)
}
# The release of a version under test: sets UNDER_TEST to none, published or a draft's id. A release that this route
# did not make, or with other files, is refused.
UNDER_TEST=
find_under_test() {
  local id info page
  release_row "$tag"
  UNDER_TEST=none
  [[ -n "$ROW" ]] || return 0
  IFS=$'\t' read -r _ id _ <<<"$ROW"
  info=$(gh api "repos/$repo/releases/$id" --jq '"\(.draft) \(.prerelease) \(.author.login)"') || die "$tag: cannot read release $id"
  case "$info" in
    "true true github-actions[bot]") UNDER_TEST=$id ;;
    "false "*)
      differs_from_manifest "$id" >&2 || die "$tag is published with other files than signed-manifest.json (above); ship the next version instead"
      page=$(gh api "repos/$repo/releases/$id" --jq '.body // ""') || die "$tag: cannot read the page of release $id"
      [[ "$info" == "false true "* ]] ||
        [[ "$(python3 -I "$here/../release/release-page.py" state <<< "$page")" =~ ^(released|promoted)$ ]] ||
        die "$tag is a full release, but its page says that it is not released: somebody published it by hand. Take it back: ci/release/promote.sh --take-back $tag"
      UNDER_TEST=published ;;
    *) die "$tag has a draft release this workflow did not make ($id: $info); delete it by hand first" ;;
  esac
}
# 1 to 3 of the header, from wherever an earlier run stopped.
publish_under_test() {
  local id aid name digest f body there
  find_under_test
  if [[ "$UNDER_TEST" == published ]]; then
    echo "release-publish: $tag is published with exactly these files; leaving it as it is"
    return
  fi
  id=$UNDER_TEST
  body=$(mktemp)
  tag_body > "$body.md" || die "$tag: cannot write the release body"
  # shellcheck disable=SC2016 # a jq program
  jq -n --arg t "$tag" --arg n "DashPay Desktop ${tag#v}" --rawfile b "$body.md" \
    '{tag_name: $t, name: $n, body: $b, draft: true, prerelease: true, make_latest: "false"}' > "$body"
  if [[ -n "$dry" ]]; then
    echo "DRY-RUN: create the draft pre-release $tag with ${#attest_files[@]} files, then publish it as a pre-release"
    return
  fi
  if [[ "$id" == none ]]; then
    id=$(gh api -X POST "repos/$repo/releases" --input "$body" --jq .id) || die "$tag: cannot create the draft release"
  else
    echo "release-publish: continuing the draft $id of $tag"
    gh api -X PATCH "repos/$repo/releases/$id" --input "$body" --silent || die "$tag: cannot update the draft release $id"
  fi
  # What an earlier run left: whole files stay, the rest goes.
  there=$(gh api "repos/$repo/releases/$id/assets" --paginate --jq '.[] | [.id, .name, (if .state == "uploaded" then (.digest // "none") else "none" end | ltrimstr("sha256:"))] | @tsv') ||
    die "$tag: cannot list the assets of the draft $id; run this again to continue"
  while IFS=$'\t' read -r aid name digest; do
    [[ -n "$aid" ]] || continue
    [[ "$digest" != "$(jq -r --arg k "$name" '.files[$k] // "not a file of this release"' "$manifest")" ]] || continue
    gh api -X DELETE "repos/$repo/releases/assets/$aid" --silent || die "$tag: cannot delete the incomplete asset $name of the draft"
  done <<< "$there"
  local have
  have=$(whole_assets "$id" | cut -f2)
  for f in "${attest_files[@]}"; do
    grep -qxF "${f##*/}" <<<"$have" || gh release upload "$tag" "$f" --repo "$repo" || die "$tag: cannot upload ${f##*/}; run this again to continue"
  done
  differs_from_manifest "$id" >&2 || die "$tag: the draft's files are not those of signed-manifest.json (above); run this again to continue"
  gh api -X PATCH "repos/$repo/releases/$id" -F draft=false -F prerelease=true -f make_latest=false --silent ||
    die "$tag: cannot publish the draft $id; run this again to continue"
  echo "release-publish: $tag is published as a pre-release under test; ci/release/promote.sh makes it Latest"
}

case "$mode" in
prepare)
  rm -rf "$out"
  if [[ "$kind" == tag ]]; then body_fits; fi
  if ((under_test)); then find_under_test; fi
  mkdir -p "$out/attest" "$out/continuous"
  # Everything attested sits flat in attest/. The continuous files have the same bytes as the run's
  # (so one attestation covers both copies), except SHA256SUMS, which lists the continuous names.
  cp "${files[@]}" ${mobile[@]+"${mobile[@]}"} "$DIST/SHA256SUMS" "$out/attest/"
  if ((${#asc[@]})); then cp "${asc[@]}" "$out/attest/"; fi
  if ((${#feed[@]})); then cp "${feed[@]}" "$out/attest/"; fi
  if [[ "$kind" == main ]]; then
    for f in "${files[@]}"; do
      n=${f##*/}
      cp "$f" "$out/continuous/$cont_prefix-${n#dashpay-desktop-"$VERSION"-}"
    done
    (cd "$out/continuous" && sha256sum "$cont_prefix"-* > SHA256SUMS && sha256sum -c SHA256SUMS)
    cp "$out/continuous"/"$cont_prefix"-* "$out/attest/"
    cp "$out/continuous/SHA256SUMS" "$out/attest/SHA256SUMS.continuous"
  fi
  jq -n \
    --arg repo "$repo" \
    --arg kind "$kind" \
    --arg tag "$tag" \
    --arg version "$VERSION" \
    --arg sha "$sha" \
    '{repo: $repo, kind: $kind, tag: $tag, version: $version, sha: $sha}' > "$out/prepare-meta.json"
  echo "release-publish: kind=$kind tag=$tag"
  ls -l "$out/attest"
  ;;

publish)
  rc_feed_src=
  [[ -d "$out/attest" && -f "$out/prepare-meta.json" ]] || die "run prepare first"
  if [[ "$kind" == tag ]]; then
    jq -e \
      --arg repo "$repo" \
      --arg kind "$kind" \
      --arg tag "$tag" \
      --arg version "$VERSION" \
      --arg sha "$sha" \
      '.repo == $repo and .kind == $kind and .tag == $tag and .version == $version and .sha == $sha' \
      "$out/prepare-meta.json" >/dev/null ||
      die "$tag: staged $out/attest was prepared for a different repo/tag/version/commit (re-run prepare for $tag @ $sha)"
  else
    jq -e --arg repo "$repo" --arg kind "$kind" '.repo == $repo and .kind == $kind' \
      "$out/prepare-meta.json" >/dev/null ||
      die "$tag: staged $out was prepared for a different repo or trigger kind"
  fi
  if [[ "$kind" == tag ]]; then
    version=${tag#v}
    tag_body > "$out/release-notes.md" || die "$tag: cannot write the release body"
    notes=(--notes-file "$out/release-notes.md")
    body_fits
    if ((under_test)); then
      verify_signed_manifest "$out/attest" "" "$manifest"
      attest_files=()
      while IFS= read -r f; do attest_files+=("$f"); done < <(find "$out/attest" -maxdepth 1 -type f | LC_ALL=C sort)
      publish_under_test
      exit 0
    fi
    # Before the release exists: a candidate whose feed has nowhere to go is not published at all.
    if ((rc_feed)); then feed_branch_exists; fi
    want_n=$((n_dist + 1 + ${#asc[@]} + ${#feed[@]}))
    if complete_release "$tag" "$want_n"; then
      if ((require_signed)); then
        verify_signed_manifest "$out/attest" "" "$manifest"
        IFS=$'\t' read -r _ existing_id _ _ <<<"$ROW"
        remote_assets=$(gh api "repos/$repo/releases/$existing_id/assets" --paginate --jq '.[]|[.id,.name,(.digest // "")]|@tsv') ||
          die "$tag: cannot list assets of existing release $existing_id to verify retry hashes"
        seen=0
        seen_names=$'\n'
        dl_tmp=$(mktemp)
        while IFS=$'\t' read -r aid aname adigest; do
          [[ -n "$aname" ]] || continue
          if [[ "$seen_names" == *$'\n'"$aname"$'\n'* ]]; then
            rm -f "$dl_tmp"
            die "$tag: existing public release has duplicate asset '$aname'"
          fi
          seen_names+="$aname"$'\n'
          want_h=$(jq -r --arg k "$aname" '.files[$k] // empty' "$manifest")
          if [[ -z "$want_h" ]]; then
            rm -f "$dl_tmp"
            die "$tag: existing public release has unexpected asset '$aname' not in signed-manifest.json"
          fi
          if [[ "$adigest" == sha256:* ]]; then
            got_h=${adigest#sha256:}
          else
            gh api -H 'Accept: application/octet-stream' "repos/$repo/releases/assets/$aid" > "$dl_tmp" || {
              rm -f "$dl_tmp"
              die "$tag: cannot download existing asset '$aname' ($aid) to verify its hash"
            }
            got_h=$(sha256_of "$dl_tmp")
          fi
          if [[ "$got_h" != "$want_h" ]]; then
            rm -f "$dl_tmp"
            die "$tag: existing public release asset '$aname' has sha256 $got_h != $want_h from signed-manifest.json; refusing to report success or delete staging"
          fi
          seen=$((seen + 1))
        done <<<"$remote_assets"
        rm -f "$dl_tmp"
        [[ $seen -eq $signed_n ]] ||
          die "$tag: existing public release verified $seen/$signed_n assets against signed-manifest.json"
        echo "release-publish: release $tag exists and all $signed_n published assets match signed-manifest.json; leaving it as it is"
      else
        echo "release-publish: release $tag exists and is complete; leaving it as it is"
        if ((rc_feed)); then
          IFS=$'\t' read -r _ existing_id _ _ <<<"$ROW"
          mkdir -p "$out/published"
          rc_feed_src="$out/published/latest.json"
          published_rc_feed "$existing_id" "$rc_feed_src"
          echo "release-publish: the candidate feed comes from release $tag's own latest.json"
        fi
      fi
    else
      # The tag exists (it triggered this run). A version (vX.Y.Z) is a full release, and GitHub picks
      # Latest by version; a release candidate (-rc.N) is a prerelease, never Latest.
      # L4: Upload the exact attested copies from $out/attest/ (re-verified against signed-manifest.json
      # when require_signed=1) so no TOCTOU change between prepare/attest and publish can slip through.
      if ((require_signed)); then
        verify_signed_manifest "$out/attest" "" "$manifest"
      fi
      attest_files=()
      while IFS= read -r f; do attest_files+=("$f"); done < <(find "$out/attest" -maxdepth 1 -type f | LC_ALL=C sort)
      [[ ${#attest_files[@]} -eq $want_n ]] ||
        die "$tag: expected $want_n attested files in $out/attest, found ${#attest_files[@]}"
      flavour=()
      if [[ "$version" == *-rc.* ]]; then
        flavour=(--prerelease --latest=false)
      elif ((!require_signed || !${#feed[@]})); then
        # An unsigned stable override (DW_ALLOW_UNSIGNED_STABLE=1) must never become Latest and take
        # /releases/latest/download/stable-update.json away from a signed release.
        flavour=(--latest=false)
      fi
      w gh release create "$tag" "${attest_files[@]}" --repo "$repo" --verify-tag \
        ${flavour[@]+"${flavour[@]}"} --title "DashPay Desktop $version" "${notes[@]}"
    fi
    if ((rc_feed)); then publish_rc_feed "${rc_feed_src:-$out/attest/latest.json}"; fi
    exit 0
  fi

  cont_notes="Latest build of main: commit $sha ([run ${GITHUB_RUN_NUMBER}]($run_url)), also published as $tag. Ad-hoc signed on macOS, unsigned on Windows and Linux; not for real funds. $verify_note"
  imm_notes="Automated preview build of commit $sha ([run ${GITHUB_RUN_NUMBER}]($run_url)). Ad-hoc signed on macOS, unsigned on Windows and Linux; not for real funds. $verify_note"
  if ((flatpak_missing)); then
    cont_notes+=$'\n\n'"$flatpak_note"
    imm_notes+=$'\n\n'"$flatpak_note"
  fi
  cont_files=("$out/continuous"/"$cont_prefix"-* "$out/continuous/SHA256SUMS")
  names=()
  for f in "${cont_files[@]}"; do names+=("${f##*/}"); done # SHA256SUMS last
  # Every name a generation may hold, SHA256SUMS last: this one's, and the Flatpak when it has none, which
  # recovery, rollback and cleanup must still cover (see the header).
  flatpak_cont=$cont_prefix-linux-x86_64.flatpak
  known=("${names[@]}")
  ((!flatpak_missing)) || known=("${names[@]:0:${#names[@]}-1}" "$flatpak_cont" SHA256SUMS)
  marker=txn.json # the transaction record of an update (see the header)

  # ---- asset helpers (all reads checked; a failed write in a rollback is reported, not fatal)
  ASSETS=
  load_assets() { # id, name, sha256 digest (empty when the API has none)
    ASSETS=$(gh api "repos/$repo/releases/$cont_id/assets" --paginate --jq '.[]|[.id,.name,(.digest // "")]|@tsv') ||
      die "cannot list the assets of the continuous release"
  }
  aid() { awk -F'\t' -v n="$1" '$2==n{print $1; exit}' <<<"$ASSETS"; }
  adigest() { awk -F'\t' -v n="$1" '$2==n{print $3; exit}' <<<"$ASSETS"; }
  rename_asset() { w gh api -X PATCH "repos/$repo/releases/assets/$1" -f name="$2" --silent; }
  delete_asset() { w gh api -X DELETE "repos/$repo/releases/assets/$1" --silent; }
  asset_body() { gh api -H 'Accept: application/octet-stream' "repos/$repo/releases/assets/$1"; }
  asset_sha() { # the sha256 of an asset: the API's digest, or the downloaded bytes
    local d id
    d=$(adigest "$1")
    if [[ "$d" == sha256:* ]]; then echo "${d#sha256:}"; return; fi
    id=$(aid "$1")
    asset_body "$id" | sha256sum | cut -d' ' -f1
  }
  # 0 when every binary canonical name matches the SHA256SUMS next to it.
  consistent() {
    local sums_id sums n want have
    sums_id=$(aid SHA256SUMS)
    [[ -n "$sums_id" ]] || return 1
    sums=$(asset_body "$sums_id") || die "cannot read the continuous SHA256SUMS"
    for n in "${known[@]}"; do
      [[ "$n" != SHA256SUMS ]] || continue
      want=$(awk -v n="$n" '$2==n{print $1; exit}' <<<"$sums")
      # A generation without the Flatpak: consistent only without one on the release.
      if [[ "$n" == "$flatpak_cont" && -z "$want" ]]; then [[ -z "$(aid "$n")" ]] || return 1; continue; fi
      [[ -n "$(aid "$n")" ]] || return 1
      have=$(asset_sha "$n") || die "cannot hash $n"
      [[ -n "$want" && "$want" == "$have" ]] || return 1
    done
  }
  # 0 when the SHA256SUMS on the release lists $1, or there is none to read.
  sums_lists() {
    local sums_id sums
    sums_id=$(aid SHA256SUMS)
    [[ -n "$sums_id" ]] || return 0
    sums=$(asset_body "$sums_id") || die "cannot read the continuous SHA256SUMS"
    awk -v n="$1" '$2==n{f=1} END{exit !f}' <<<"$sums"
  }
  # Put the old generation back: each <name>.old replaces <name> (present or missing); stray <name>.new go.
  # Keeps going after a failed step and returns 1 if any failed.
  restore_olds() {
    local rc=0 n id oid nid
    ASSETS=$(gh api "repos/$repo/releases/$cont_id/assets" --paginate --jq '.[]|[.id,.name,(.digest // "")]|@tsv') || return 1
    for n in "${known[@]}"; do
      id=$(aid "$n"); oid=$(aid "$n.old"); nid=$(aid "$n.new")
      if [[ -n "$oid" ]]; then
        if [[ -n "$id" ]]; then delete_asset "$id" || rc=1; fi
        rename_asset "$oid" "$n" || rc=1
      fi
      if [[ -n "$nid" ]]; then delete_asset "$nid" || rc=1; fi
    done
    return $rc
  }
  drop_marker() { # the transaction record, once the assets, tag and notes agree again
    local id
    ASSETS=$(gh api "repos/$repo/releases/$cont_id/assets" --paginate --jq '.[]|[.id,.name,(.digest // "")]|@tsv') || return 1
    id=$(aid "$marker")
    if [[ -n "$id" ]]; then delete_asset "$id"; fi
  }
  # Step 1: what an interrupted earlier run left. Assets first (leftover <name>.new / <name>.old), then the
  # tag and notes are set to match whichever generation the assets ended up as, using the transaction record.
  recover() {
    local n id oid nid mid txn left=0 want_sums t nn
    load_assets
    for n in "${known[@]}"; do
      [[ -z "$(aid "$n.new")$(aid "$n.old")" ]] || left=1
    done
    # A Flatpak that SHA256SUMS does not list is in no generation: a rollback whose delete of it was lost.
    if ((!left)) && [[ -n "$(aid "$flatpak_cont")" ]] && ! sums_lists "$flatpak_cont"; then left=1; fi
    mid=$(aid "$marker")
    ((left)) || [[ -n "$mid" ]] || return 0
    echo "release-publish: continuous has leftovers of an interrupted update; recovering"
    if ((left)); then
      for n in "${known[@]}"; do # a new file that was never promoted is not authoritative
        nid=$(aid "$n.new")
        if [[ -n "$nid" ]]; then delete_asset "$nid" || die "recovery: cannot delete $n.new"; fi
      done
      load_assets
      for n in "${known[@]}"; do # a promotion cut off between its two renames: put the old file back
        [[ "$n" != "$flatpak_cont" ]] || continue
        id=$(aid "$n"); oid=$(aid "$n.old")
        if [[ -z "$id" && -n "$oid" ]]; then rename_asset "$oid" "$n" || die "recovery: cannot restore $n"; fi
      done
      # The Flatpak last, against SHA256SUMS: a generation without one retired it, and that is not a gap.
      load_assets
      id=$(aid "$flatpak_cont"); oid=$(aid "$flatpak_cont.old")
      if [[ -z "$id" && -n "$oid" ]] && sums_lists "$flatpak_cont"; then
        rename_asset "$oid" "$flatpak_cont" || die "recovery: cannot restore $flatpak_cont"
      fi
      if [[ -n "$dry" ]]; then return 0; fi
      load_assets
      if consistent; then
        echo "release-publish: the generation is consistent; dropping the .old copies"
        for n in "${known[@]}"; do
          oid=$(aid "$n.old")
          if [[ -n "$oid" ]]; then delete_asset "$oid" || die "recovery: cannot delete $n.old"; fi
        done
      else
        echo "release-publish: binaries and SHA256SUMS disagree; rolling back to the old generation"
        restore_olds || die "recovery: rollback failed; see the repair procedure in release-publish.sh"
        # A Flatpak the rolled-back generation added is not part of the old one.
        load_assets
        id=$(aid "$flatpak_cont")
        if [[ -n "$id" ]] && ! sums_lists "$flatpak_cont"; then
          delete_asset "$id" || die "recovery: cannot delete $flatpak_cont, which SHA256SUMS does not list"
        fi
      fi
    fi
    [[ -z "$dry" ]] || return 0
    if [[ -n "$mid" ]]; then
      load_assets
      txn=$(asset_body "$mid") || die "recovery: cannot read the transaction record"
      want_sums=$(jq -r .new_sums <<<"$txn")
      if [[ -n "$(aid SHA256SUMS)" && "$(asset_sha SHA256SUMS)" == "$want_sums" ]]; then
        t=$(jq -r .new_sha <<<"$txn"); nn=$(jq -r .new_notes <<<"$txn")
      else
        t=$(jq -r .old_sha <<<"$txn"); nn=$(jq -r .old_notes <<<"$txn")
      fi
      echo "release-publish: setting the continuous tag and notes to match its assets (${t:-no tag})"
      if [[ -n "$t" ]]; then
        w gh api -X PATCH "repos/$repo/git/refs/tags/continuous" -f sha="$t" -F force=true --silent || die "recovery: cannot set the tag"
      fi
      w gh release edit continuous --repo "$repo" --notes "$nn" --prerelease --latest=false || die "recovery: cannot set the notes"
      delete_asset "$mid" || die "recovery: cannot delete the transaction record"
    fi
  }

  # ---- the reads that decide what to write come first: a failed one stops the script before any write
  if complete_release "$tag" $((n_dist + 1)); then imm=1; else imm=0; fi
  if probe gh api "repos/$repo/git/ref/tags/continuous" --jq .object.sha; then cur=$PROBE_OUT; else cur=; fi
  release_row continuous
  cont_id=
  if [[ -n "$ROW" ]]; then
    IFS=$'\t' read -r _ cont_id cont_draft _ <<<"$ROW"
    [[ "$cont_draft" == false ]] || die "the continuous release is a draft: publish or delete it by hand"
    load_assets
  fi

  # main: the immutable per-run prerelease. Never edited once it exists.
  if ((imm)); then
    echo "release-publish: release $tag exists and is complete; immutable, leaving it as it is"
  else
    w gh release create "$tag" "${files[@]}" "$DIST/SHA256SUMS" --repo "$repo" --target "$sha" \
      --prerelease --latest=false --title "DashPay Desktop preview $VERSION" --notes "$imm_notes"
  fi

  # main: the rolling prerelease. An interrupted earlier update is repaired first, whichever run this is.
  if [[ -n "$cont_id" ]]; then
    recover
    if probe gh api "repos/$repo/git/ref/tags/continuous" --jq .object.sha; then cur=$PROBE_OUT; else cur=; fi
  fi
  if [[ -n "$cur" && "$cur" != "$sha" ]] && git cat-file -e "$cur^{commit}" 2>/dev/null \
    && git merge-base --is-ancestor "$sha" "$cur"; then
    echo "release-publish: continuous is at $cur, newer than $sha; not moving it back"
    exit 0
  fi
  if [[ -z "$cont_id" ]]; then
    # No release yet; a tag may still be there from an earlier one.
    [[ -z "$cur" || "$cur" == "$sha" ]] || w gh api -X PATCH "repos/$repo/git/refs/tags/continuous" -f sha="$sha" -F force=true --silent
    w gh release create continuous "${cont_files[@]}" --repo "$repo" --target "$sha" \
      --prerelease --latest=false --title "DashPay Desktop continuous" --notes "$cont_notes"
    exit 0
  fi

  # Step 2: the transaction record, then the new generation under temporary names.
  old_notes=$(gh api "repos/$repo/releases/$cont_id" --jq '.body // ""') || die "cannot read the continuous notes"
  stage=$(mktemp -d)
  jq -n --arg old_sha "$cur" --arg old_notes "$old_notes" --arg new_sha "$sha" --arg new_notes "$cont_notes" \
    --arg new_sums "$(sha256sum < "$out/continuous/SHA256SUMS" | cut -d' ' -f1)" \
    '{old_sha: $old_sha, old_notes: $old_notes, new_sha: $new_sha, new_notes: $new_notes, new_sums: $new_sums}' > "$stage/$marker"
  w gh release upload continuous "$stage/$marker" --repo "$repo" || { drop_marker || true; die "cannot record the update"; }
  for n in "${names[@]}"; do
    cp "$out/continuous/$n" "$stage/$n.new"
    w gh release upload continuous "$stage/$n.new" --repo "$repo" || { restore_olds && drop_marker || true; die "upload of $n.new failed"; }
  done
  if [[ -n "$dry" ]]; then
    echo "DRY-RUN: then, for each of ${names[*]} (SHA256SUMS last): rename <name> to <name>.old, <name>.new to <name>$( ((!flatpak_missing)) || echo "; rename $flatpak_cont to $flatpak_cont.old before SHA256SUMS"); move the tag to $sha; edit the notes; delete the .old assets and the record"
    exit 0
  fi
  # Steps 3-5, with rollback on any failure and on a cancel.
  tag_moved=
  notes_touched=
  added=() # names the old generation lacks: a rollback deletes them
  fail() {
    local ok=1
    echo "release-publish: $* ; rolling back the continuous release" >&2
    trap '' INT TERM
    if [[ -n "$tag_moved" && -n "$cur" ]]; then
      w gh api -X PATCH "repos/$repo/git/refs/tags/continuous" -f sha="$cur" -F force=true --silent || { ok=0; echo "release-publish: could not move the tag back to $cur" >&2; }
    fi
    if [[ -n "$notes_touched" ]]; then
      w gh release edit continuous --repo "$repo" --notes "$old_notes" --prerelease --latest=false || { ok=0; echo "release-publish: could not restore the notes" >&2; }
    fi
    if ((${#added[@]})); then
      local n id
      ASSETS=$(gh api "repos/$repo/releases/$cont_id/assets" --paginate --jq '.[]|[.id,.name,(.digest // "")]|@tsv') || ok=0
      for n in "${added[@]}"; do
        id=$(aid "$n")
        if [[ -n "$id" ]]; then delete_asset "$id" || { ok=0; echo "release-publish: could not delete the new $n" >&2; }; fi
      done
    fi
    restore_olds || { ok=0; echo "release-publish: ROLLBACK INCOMPLETE: rename each <name>.old over <name> (delete <name> first if present) and delete <name>.new, or re-run this job" >&2; }
    # The record stays when anything above failed: the next run's recovery finishes the job with it.
    if ((ok)); then drop_marker || echo "release-publish: could not delete $marker; the next run removes it" >&2; fi
    exit 1
  }
  trap 'fail "interrupted"' INT TERM
  load_assets
  for n in "${names[@]}"; do
    [[ -n "$(aid "$n.new")" ]] || fail "$n.new is not on the release"
  done
  for n in "${known[@]}"; do # SHA256SUMS is last in known
    id=$(aid "$n"); nid=$(aid "$n.new")
    if ((flatpak_missing)) && [[ "$n" == "$flatpak_cont" ]]; then # retired: step 5 deletes it, a rollback restores it
      if [[ -n "$id" ]]; then rename_asset "$id" "$n.old" || fail "cannot retire $n"; fi
      continue
    fi
    if [[ -n "$id" ]]; then rename_asset "$id" "$n.old" || fail "cannot rename $n to $n.old"; else added+=("$n"); fi
    rename_asset "$nid" "$n" || fail "cannot promote $n.new"
  done
  if [[ -n "$cur" ]]; then
    tag_moved=1 # before the call: a PATCH that landed but reported an error is moved back too
    w gh api -X PATCH "repos/$repo/git/refs/tags/continuous" -f sha="$sha" -F force=true --silent || fail "cannot move the tag"
  else
    w gh api -X POST "repos/$repo/git/refs" -f ref=refs/tags/continuous -f sha="$sha" --silent || fail "cannot create the tag"
  fi
  notes_touched=1 # likewise: a notes edit that landed but reported an error is undone too
  w gh release edit continuous --repo "$repo" --notes "$cont_notes" --prerelease --latest=false || fail "cannot edit the notes"
  trap - INT TERM
  # Step 5: the old generation goes only now; a failure here leaves harmless .old files for the next recovery.
  load_assets
  for n in "${known[@]}"; do
    oid=$(aid "$n.old")
    if [[ -n "$oid" ]]; then delete_asset "$oid" || echo "release-publish: warning: could not delete $n.old; the next run removes it" >&2; fi
  done
  # The first successful renamed generation supersedes the legacy assets.
  for n in "${names[@]}"; do
    [[ "$n" == "$cont_prefix-"* ]] || continue
    id=$(aid "DashWallet-continuous-${n#"$cont_prefix"-}")
    if [[ -n "$id" ]]; then delete_asset "$id" || echo "release-publish: warning: could not remove the legacy asset for $n" >&2; fi
  done
  drop_marker || echo "release-publish: warning: could not delete $marker; the next run removes it" >&2
  ;;
*) die "unknown mode $mode" ;;
esac
