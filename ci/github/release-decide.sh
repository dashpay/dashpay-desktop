#!/usr/bin/env bash
# GitHub Actions (release.yml, `decide` job, read-only): what this run builds and whether it may publish.
# Appends build=, publish=, stable_tag=, signed_stable=, signed_rc=, detached=, sign_macos=, rc_feed=, mobile= and
# sign_android=true|false to $GITHUB_OUTPUT.
#
#   ci/github/release-decide.sh
#
# Needs: GITHUB_EVENT_NAME, GITHUB_REF, GITHUB_SHA, GITHUB_REPOSITORY, GITHUB_OUTPUT, and a checkout of
# full history (fetch-depth: 0). DECIDE_BASE is the commit the change is measured from: the push's
# `before` or the pull request's base.
#
# publish     a push to main or a release tag (release-publish.sh classify), in this repository, whose
#             commit is an ancestor of a freshly fetched origin/main. A release tag on a commit outside
#             main therefore never starts the job that holds write permissions. This check runs in the
#             read-only job; release-publish.sh repeats it.
# stable_tag     publish, on a final stable tag vX.Y.Z (never rc, dry-run, main or dispatch).
# signed_stable  stable_tag, unless DW_ALLOW_UNSIGNED_STABLE=1 is set (and DW_SIGNING_REQUIRED != 1).
#                Only signed_stable=true embeds the stable update manifest URL, packs unsigned-macos /
#                unsigned.SHA256SUMS, and waits for detached signatures; under DW_ALLOW_UNSIGNED_STABLE=1
#                the build ships without an updater endpoint so it never trusts an unrotated key.
# signed_rc      publish, on a release candidate tag vX.Y.Z-rc.N, when the repository variable DW_SIGN_RC=1
#                opts candidates in to detached signing (docs/release/RC-SIGNING.md). Packs the same
#                unsigned signing inputs and waits for release-publish-signed.yml like a stable tag, but
#                never embeds the updater feed URL. Unset, a candidate stays keyless and publishes at once.
# detached       signed_stable or signed_rc: the run packs signing inputs and waits for detached signatures.
# sign_macos     CI's own Developer ID signs, notarizes and staples the macOS app in the run (release.yml macos-sign):
#                - on every release candidate tag vX.Y.Z-rc.N that publishes and is not signed_rc, unless the repository
#                  variable DW_RC_MACOS_SIGNING=0 turns it off, and on a rehearsal tag vX.Y.Z-signcheck.N, in this
#                  repository, on a commit of origin/main, which builds and signs like a candidate and publishes nothing
#                  (docs/release/RC-SIGNING.md). Windows and Linux stay keyless, and the candidate publishes at once;
#                - on a signed_stable tag, unless the repository variable DW_STABLE_MACOS_LOCAL=1 leaves the macOS app to
#                  the signer's Mac (DW_RC_MACOS_SIGNING does not apply). The tag stays detached: macos-sign makes the
#                  detached signature, notarized app archive and signed dmg the signer would, and the Windows, PGP and
#                  stable update manifest signatures are still made offline (docs/release/SIGNING.md).
# rc_feed        sign_macos on a candidate or rehearsal tag (never a stable_tag), unless the repository variable
#                DW_RC_UPDATER=0 turns it off: the candidate embeds the candidate update feed (tauri-build.sh
#                DW_RC_UPDATER=1), macos-sign packs its notarized app archive, and the dashpay-desktop-rc-feed job, in the
#                `release-signing` environment, signs the candidate's latest.json with CI's candidate updater key
#                (docs/release/updater.md). A rehearsal tag signs it and publishes nothing.
# mobile         build, not on a pull request or a push to main, and not on a stable tag vX.Y.Z (on main or not) or a
#                signed_rc candidate: the run also builds the phone apps (release.yml android and ios;
#                docs/release/MOBILE-CANDIDATES.md). Only a keyless candidate publishes them; the schedule, a dispatch and
#                a dry-run or rehearsal tag upload them as CI artifacts. A push to main starts no run (release.yml has no
#                branch trigger); were it to, its publish (`continuous`) takes no phone build.
# sign_android   a keyless candidate that publishes (a release candidate tag vX.Y.Z-rc.N, publish, not signed_rc), or a
#                vX.Y.Z-signcheck.N rehearsal as for sign_macos: the android-sign job, in the `release-signing`
#                environment, signs the APK with CI's candidate Android key, or says that key is not configured.
# build       always, except a branch push or pull request that changes only documentation and files no
#             release bundle is built from (docs, *.md, the unrelated workflows), and a scheduled run or a dispatch
#             on main when DECIDE_DEFER=true (release-preempt.sh defer: a release tag's run has not finished, so
#             this run leaves it the macOS runners). Tags, pushes and other dispatches always build.
set -euo pipefail

event=${GITHUB_EVENT_NAME:?}
ref=${GITHUB_REF:?}
sha=${GITHUB_SHA:?}
repo=${GITHUB_REPOSITORY:?}
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)

kind=$("$here/release-publish.sh" classify)
[[ -n "${DECIDE_NO_FETCH:-}" ]] || git fetch --quiet --no-tags origin '+refs/heads/main:refs/remotes/origin/main'

publish=false
if [[ "$kind" == skip ]]; then
  echo "decide: $event on $ref publishes nothing"
elif [[ "$repo" != dashpay/dashpay-desktop ]]; then
  echo "decide: $repo is not the release repository; publishing nothing"
else
  [[ "$(git rev-parse --is-shallow-repository)" == false ]] || { echo "::error::decide: shallow checkout; cannot check ancestry" >&2; exit 1; }
  if git merge-base --is-ancestor "$sha" refs/remotes/origin/main; then
    publish=true
  else
    echo "::warning::decide: $sha is not on origin/main; $ref publishes nothing"
  fi
fi

build=true
base=
if [[ "$event" == push ]]; then
  base=$(git merge-base refs/remotes/origin/main "$sha" 2>/dev/null || true)
elif [[ "$event" == pull_request ]]; then
  base=${DECIDE_BASE:-}
fi
if [[ "$ref" != refs/heads/main && "$ref" != refs/tags/* ]] && [[ -n "$base" ]] && git cat-file -e "$base^{commit}" 2>/dev/null; then
  changed=$(git diff --no-renames --name-only "$base" "$sha")
  other=$(grep -vE '^(docs/|\.github/workflows/(ci|gate|nightly|tauri-selftest)\.yml$)|\.md$' <<<"$changed" || true)
  if [[ -n "$changed" && -z "$other" ]]; then
    build=false
    echo "decide: only documentation and unrelated files changed; no build"
  fi
fi

if [[ "${DECIDE_DEFER:-}" == true ]] && [[ "$event" == schedule || ("$event" == workflow_dispatch && "$ref" == refs/heads/main) ]]; then
  build=false
  echo "decide: a release tag's run has not finished; this $event run builds nothing"
fi

stable_tag=false
if [[ "$publish" == true && "$event" == push && "$ref" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  stable_tag=true
fi

signed_stable=false
if [[ "$stable_tag" == true ]] && [[ "${DW_ALLOW_UNSIGNED_STABLE:-}" != 1 || "${DW_SIGNING_REQUIRED:-}" == 1 ]]; then
  signed_stable=true
fi

signed_rc=false
if [[ "$publish" == true && "$event" == push && "$ref" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+-rc\.[0-9]+$ && "${DW_SIGN_RC:-}" == 1 ]]; then
  signed_rc=true
fi
detached=false
if [[ "$signed_stable" == true || "$signed_rc" == true ]]; then
  detached=true
fi

sign_macos=false
if [[ "$event" == push && "${DW_RC_MACOS_SIGNING:-}" != 0 ]]; then
  if [[ "$publish" == true && "$signed_rc" == false && "$ref" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+-rc\.[0-9]+$ ]] ||
    { [[ "$ref" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+-signcheck\.[0-9]+$ && "$repo" == dashpay/dashpay-desktop ]] &&
      [[ "$(git rev-parse --is-shallow-repository)" == false ]] && git merge-base --is-ancestor "$sha" refs/remotes/origin/main; }; then
    sign_macos=true
  fi
fi
if [[ "$signed_stable" == true && "${DW_STABLE_MACOS_LOCAL:-}" != 1 ]]; then
  sign_macos=true
fi

rc_feed=false
if [[ "$sign_macos" == true && "$stable_tag" == false && "${DW_RC_UPDATER:-}" != 0 ]]; then
  rc_feed=true
fi

mobile=false
if [[ "$build" == true && "$event" != pull_request && ! ("$event" == push && "$ref" == refs/heads/main) &&
  ! "$ref" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+$ && "$signed_rc" == false ]]; then
  mobile=true
fi

sign_android=false
if [[ "$mobile" == true && "$event" == push ]]; then
  if [[ "$publish" == true && "$ref" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+-rc\.[0-9]+$ ]] ||
    { [[ "$ref" =~ ^refs/tags/v[0-9]+\.[0-9]+\.[0-9]+-signcheck\.[0-9]+$ && "$repo" == dashpay/dashpay-desktop ]] &&
      [[ "$(git rev-parse --is-shallow-repository)" == false ]] && git merge-base --is-ancestor "$sha" refs/remotes/origin/main; }; then
    sign_android=true
  fi
fi

echo "decide: kind=$kind publish=$publish build=$build stable_tag=$stable_tag signed_stable=$signed_stable signed_rc=$signed_rc detached=$detached sign_macos=$sign_macos rc_feed=$rc_feed mobile=$mobile sign_android=$sign_android"
{
  echo "publish=$publish"
  echo "build=$build"
  echo "stable_tag=$stable_tag"
  echo "signed_stable=$signed_stable"
  echo "signed_rc=$signed_rc"
  echo "detached=$detached"
  echo "sign_macos=$sign_macos"
  echo "rc_feed=$rc_feed"
  echo "mobile=$mobile"
  echo "sign_android=$sign_android"
} >> "${GITHUB_OUTPUT:?}"
