# shellcheck shell=bash disable=SC2154 # repo is the calling script's
# What build-files.sh and signed-files.sh share: downloads and checksums, also in Git Bash on Windows. Sourced, with `repo` set
# and a `die` that ends the script.

# sha256: the checksum of stdin. Of a file by its name, sha256sum would mark a Windows path.
sha256() { if command -v sha256sum > /dev/null; then sha256sum; else shasum -a 256; fi | cut -d' ' -f1; }

# artifact RUN NAME DIR: downloads the run's artifact into DIR, which it makes. Tried three times.
artifact() {
  local n
  for n in 1 2 3; do
    rm -rf "$3"
    ! gh run download "$1" --repo "$repo" -n "$2" -D "$3" >&2 || return 0
    [[ $n == 3 ]] || sleep "${DW_RETRY_SECONDS:-5}"
  done
  die "cannot download $2 from run $1"
}

# regular FILE: it is a file with something in it, and no link.
regular() { [[ -f "$1" && ! -L "$1" && -s "$1" ]] || die "there is no regular file ${1##*/}"; }

# listed LIST NAME: the one line of LIST for the file NAME.
listed() {
  local line
  line=$(awk -v n="$2" '$2 == n' "$1")
  [[ "$line" =~ ^[0-9a-f]{64}\ \ [A-Za-z0-9._-]+$ ]] || die "${1##*/} does not list $2 exactly once"
  echo "$line"
}

# take FILE LIST DIR: moves FILE into DIR when it has the checksum that LIST names.
take() {
  local line
  line=$(listed "$2" "${1##*/}") || exit 1
  regular "$1"
  [[ "$(sha256 < "$1")" == "${line%% *}" ]] || die "${1##*/} has another checksum than ${2##*/} lists"
  mv "$1" "$3/"
  echo "${1##*/}: ${line%% *}" >&2
}
