#!/usr/bin/env bash
# From now on, github.com is this machine, and the files in DIR are its Latest release: an installed copy finds, downloads and
# checks an update that is not published yet. Only for the throwaway runner of an app-test workflow; stop.sh undoes it.
#
#   ci/update-test/start.sh owner/name DIR vX.Y.Z LOG
#
# It makes a certificate authority that this machine trusts, and a line in /etc/hosts. The authority's key is deleted before
# anything trusts it, and the server deletes its own key once it has read it. Both only ever lie in a private directory
# that no workflow uploads. The app is not told anything: it checks the update manifest and the file with its pinned keys, as
# always. LOG names who asked for what.
set -euo pipefail
repo=$1 dir=$2 tag=$3 log=$4
die() { echo "::error::update-test: $*" >&2; exit 1; }
[[ "${GITHUB_ACTIONS:-}" == true && -n "${RUNNER_TEMP:-}" ]] || die "this changes what the machine trusts: it only runs on a throwaway runner"
[[ "$repo" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] || die "the repository must be owner/name"
[[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "the tag must be vX.Y.Z"
[[ -s "$dir/stable-update.json" ]] || die "$dir has no update manifest"
here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
work=$RUNNER_TEMP/update-test
[[ ! -e "$work" ]] || die "there is a stand-in already"
sudo=sudo hosts=/etc/hosts curl=(curl) python=python3
[[ $EUID -ne 0 ]] || sudo=
windows=
if [[ $(uname) == MINGW* ]]; then
  # A Windows runner's user is an administrator, and Windows' own curl asks Windows whether it trusts the certificate.
  windows=1 sudo='' hosts=$(cygpath -u "$SYSTEMROOT")/System32/drivers/etc/hosts python=python
  curl=("$(cygpath -u "$SYSTEMROOT")/System32/curl.exe" --ssl-no-revoke)
fi

# Git Bash cannot set the mode of a directory there, and the runner has no other user.
if [[ -n "$windows" ]]; then mkdir "$work"; else mkdir -m 700 "$work"; fi

"$here/certificate.sh" "$work"
if [[ $(uname) == Darwin ]]; then
  $sudo security add-trusted-cert -d -r trustRoot -k /Library/Keychains/System.keychain "$work/ca.crt"
elif [[ -n "$windows" ]]; then
  MSYS2_ARG_CONV_EXCL='*' certutil.exe -f -addstore Root "$(cygpath -w "$work/ca.crt")" > /dev/null
else
  $sudo install -m 644 "$work/ca.crt" /usr/local/share/ca-certificates/update-test.crt
  $sudo update-ca-certificates > /dev/null
fi
: > "$log"
# shellcheck disable=SC2024 # the logs are this user's, so that the workflow can read them
$sudo nohup $python -I "$here/serve-as-latest.py" "$repo" "$dir" "$tag" "$work/chain.crt" "$work/key.pem" "$log" > "$log.server" 2>&1 < /dev/null &
[[ -z "$windows" ]] || echo >> "$hosts"
echo "127.0.0.1 github.com # update-test" | $sudo tee -a "$hosts" > /dev/null
[[ -z "$windows" ]] || ipconfig.exe //flushdns > /dev/null
[[ $(uname) != Darwin ]] || { $sudo dscacheutil -flushcache; $sudo killall -HUP mDNSResponder || true; }
for _ in $(seq 20); do
  if "${curl[@]}" -fsS -m 5 -o "$work/got" "https://github.com/$repo/releases/latest/download/stable-update.json"; then
    cmp "$work/got" "$dir/stable-update.json" || die "github.com does not answer with this version's update manifest"
    [[ ! -e "$work/key.pem" ]] || die "the server's key is still there"
    echo "github.com serves $tag as Latest on this machine"
    exit 0
  fi
  sleep 1
done
cat "$log.server" >&2
die "the stand-in for github.com does not answer"
