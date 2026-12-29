#!/usr/bin/env bash
# Did the way a wallet is stored change between two releases? By the list in ci/release/stored-formats.txt, not by a
# person's judgement (docs/release/STABLE-SIGNING.md).
#
#   ci/release/stored-formats.sh changed OLD NEW [--phones]
#       prints each stored format that differs between the two commits; no output means none does. A format only one of
#       them has differs too. Formats of the phone apps count only with --phones: a stable release ships desktop files.
#       What it ignores, and where the lists disagree, goes to stderr
#   ci/release/stored-formats.sh check
#       the list names every version constant in rust/, and nothing that is gone
#
# It sees declared versions and migrations. A change of an encoding whose version nobody raised goes unnoticed, as it
# would in the app itself.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
list=ci/release/stored-formats.txt

entries() { grep -vE '^(#|$)' || true; }
die() { echo "::error::stored-formats: $*" >&2; exit 1; }
has() { # has COMMIT PATH
  local there
  there=$(git ls-tree "$1" -- "$2") || die "cannot look for $2 at $1"
  [[ -n "$there" ]]
}

# definition NAME: the Rust struct or enum NAME from stdin with its serde attributes, without comments and other attributes.
# Prints nothing when it is not there, and fails when it does not end.
definition() {
  awk -v name="$1" '
    function depth(text,   opened, closed) { # brackets of any kind, but not in strings
      gsub(/"([^"\\]|\\.)*"/, "", text)
      opened = gsub(/[\[({]/, "", text)
      closed = gsub(/[])}]/, "", text)
      return opened - closed
    }
    { gsub(/[[:space:]]+/, " "); sub(/^ /, ""); sub(/(^| )\/\/.*/, ""); sub(/ $/, "") }
    $0 == "" { next }
    in_attribute || /^#\[/ {
      attribute = in_attribute ? attribute " " $0 : $0
      open_in_it = (in_attribute ? open_in_it : 0) + depth($0)
      in_attribute = open_in_it > 0
      if (in_attribute) next
      if (attribute ~ /^#\[serde/) { if (on) print attribute; else attributes = attributes attribute "\n" }
      next
    }
    !on && $0 ~ "^(pub(\\([^)]*\\))? )?(struct|enum) " name "( |<|\\(|;|$)" { printf "%s", attributes; on = 1; level = 0; opened = 0 }
    !on { attributes = ""; next }
    {
      print
      level += depth($0)
      if ($0 ~ /[({]/) opened = 1
      if (level == 0 && (/;$/ || (opened && /}$/))) { done = 1; exit }
    }
    END { if (on && !done) exit 1 }'
}

# What commit $1 has for the entry PATH ($2) and NAME ($3, may be empty). Nothing when it is not there.
value() {
  local text
  has "$1" "$2" || return 0
  if [[ -z "$3" ]]; then
    git ls-tree -r "$1" -- "$2"
    return
  fi
  text=$(git show "$1:$2") || die "cannot read $2 at $1"
  case $3 in
    type:*) definition "${3#type:}" <<< "$text" || die "cannot read ${3#type:} in $2 at $1 to its end" ;;
    *) python3 -I ci/release/rust-constant.py "$3" <<< "$text" || die "cannot read $3 in $2 at $1 to its end" ;;
  esac
}

case ${1:-} in
changed)
  old=$(git rev-parse --verify "${2:?OLD}^{commit}") new=$(git rev-parse --verify "${3:?NEW}^{commit}")
  [[ -z "${4:-}" || "$4" == --phones ]] || { echo "unknown option: $4" >&2; exit 2; }
  # A constant can have moved since: the lists of both versions count, and the one here. Where they disagree, "stored" wins
  # over "phone", and that over "-": no single line in one of them can hide a change.
  here=$(entries < "$list") || die "cannot read $list"
  [[ -n "$here" ]] || die "$list is empty"
  has "$new" "$list" || die "$3 has no $list, so nothing says what it stores"
  news=$(git show "$new:$list") || die "cannot read $list at $3"
  news=$(entries <<< "$news")
  [[ -n "$news" ]] || die "$list is empty at $3"
  olds= # a version from before the list
  if has "$old" "$list"; then olds=$(git show "$old:$list") || die "cannot read $list at $2"; olds=$(entries <<< "$olds"); fi
  all=$(printf '%s\n' "$here" "$news" "$olds" | awk '
    NF {
      rank = $1 == "-" ? 1 : $1 == "phone" ? 2 : 3
      key = $0
      sub(/^(-|phone) /, "", key)
      if (!(key in best)) order[++n] = key
      if (best[key] && best[key] != rank) differ[key] = 1
      if (rank > best[key]) { best[key] = rank; line[key] = $0 }
    }
    END {
      for (i = 1; i <= n; i++) {
        print line[order[i]]
        if (order[i] in differ) print "stored-formats: the lists disagree about this one, and the strictest counts: " line[order[i]] > "/dev/stderr"
      }
    }')
  compared=0
  while read -r path name rest; do
    line=$path${name:+ $name}${rest:+ $rest}
    [[ "$path" != - ]] || continue
    if [[ "$path" == phone ]]; then
      [[ "${4:-}" == --phones ]] || continue
      path=$name name=$rest
    fi
    was=$(value "$old" "$path" "$name")
    is=$(value "$new" "$path" "$name")
    if [[ -z "$was$is" ]]; then
      # Only on main: newer than both versions. In a list of theirs, it must be there.
      ! grep -qxF -- "$line" <<< "$news"$'\n'"$olds" || die "the list names $path${name:+ $name}, but neither $2 nor $3 has it"
      echo "stored-formats: ignored, because only the list here names it and neither $2 nor $3 has it: $line" >&2
      continue
    fi
    compared=$((compared + 1))
    [[ "$was" == "$is" ]] || echo "$path${name:+ $name}"
  done <<< "$all"
  ((compared)) || die "nothing to compare between $2 and $3"
  ;;
check)
  rc=0
  all=$(entries < "$list" | sed -E 's/^(-|phone) //')
  [[ -n "$all" ]] || die "$list is empty"
  listed=$(awk 'NF == 2 && $2 !~ /^type:/' <<< "$all" | LC_ALL=C sort)
  dup=$(uniq -d <<< "$listed")
  [[ -z "$dup" ]] || { echo "::error file=$list::listed twice: $dup" >&2; rc=1; }
  # Unit tests in files of their own are left out; their constants describe other versions' files.
  found=$(git grep --untracked -hoE --heading 'const ([A-Z0-9]+_)*((SCHEMA|FORMAT|VERSION|VER)(_[A-Z0-9]+)*|[A-Z0-9]+_V): ' -- 'rust/crates/*.rs' 'rust/bin/*.rs' \
    ':!*/tests/*' ':!*/tests.rs' ':!*_tests.rs' ':!*/testing.rs' |
    awk '/^rust\// { path = $0; next } { sub(/^const /, ""); sub(/: $/, ""); print path, $0 }' | LC_ALL=C sort -u)
  while read -r line; do
    [[ -n "$line" ]] || continue
    echo "::error file=$list::$line is a version constant the list does not name: is it the version of something a wallet stores?" >&2
    rc=1
  done < <(LC_ALL=C comm -23 <(echo "$found") <(echo "$listed"))
  while read -r line; do
    [[ -n "$line" ]] || continue
    echo "::error file=$list::$line is gone: remove it, or name what replaced it" >&2
    rc=1
  done < <(LC_ALL=C comm -13 <(echo "$found") <(echo "$listed"))
  while read -r path; do
    [[ -e "$path" ]] || { echo "::error file=$list::$path is gone" >&2; rc=1; }
  done < <(awk 'NF == 1' <<< "$all")
  # A stored type, and every type of ours inside it.
  while read -r path name; do
    [[ -n "$path" ]] || continue
    body=$([[ ! -f "$path" ]] || definition "${name#type:}" < "$path") || body=
    [[ -n "$body" ]] || { echo "::error file=$list::$path has no ${name#type:} that can be read to its end" >&2; rc=1; continue; }
    for inner in $(sed -E 's/#\[[^]]*\]//' <<< "$body" | tail -n +2 | grep -oE '[A-Z][A-Za-z0-9]*[a-z][A-Za-z0-9]*' | LC_ALL=C sort -u); do
      # A field's type, or what an enum's variant holds; not the variant's own name.
      grep -qE "(:|\\(|<|, ?)[^=]*(^|[^A-Za-z0-9_])$inner([^A-Za-z0-9_]|$)" <<< "$(tail -n +2 <<< "$body")" || continue
      # An alias in the same file names no type of ours; what it stands for is the reader's to check.
      ! grep -qE "^(pub(\\([^)]*\\))? )?type $inner( |<)" "$path" || continue
      # The one in the same file; without one there, every type of that name in the crate: which is meant is for a person to say.
      files=$(git grep --untracked -lE "^(pub(\\([^)]*\\))? )?(struct|enum) $inner( |<|\\(|;|$)" -- "$(cut -d/ -f1-3 <<< "$path")/src/*.rs") || files=
      ! grep -qxF "$path" <<< "$files" || files=$path
      while read -r file; do
        [[ -n "$file" ]] || continue
        grep -qxF "$file type:$inner" <<< "$all" ||
          { echo "::error file=$list::$path ${name#type:} holds a $inner, and the list does not name the one in $file" >&2; rc=1; }
      done <<< "$files"
    done
  done < <(awk '$2 ~ /^type:/' <<< "$all")
  exit "$rc"
  ;;
*) echo "usage: $0 changed OLD NEW [--phones] | check" >&2; exit 2 ;;
esac
