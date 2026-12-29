#!/usr/bin/env python3
"""Every definition of the constant NAME in the Rust source on stdin, for stored-formats.sh, one to a line and to its end.

  rust-constant.py NAME

Comments, blanks outside of texts and a last comma are left out, so that new line breaks are no change. Prints nothing when
there is none, and fails when one does not end.
"""
import re
import sys

TOKEN = re.compile(
    r"""(?P<line>//[^\n]*)
    |(?P<block>/\*)
    |(?P<text>(?:br|cr|r)(?P<hash>\#*)".*?"(?P=hash) | (?:b|c)?"(?:[^"\\]|\\.)*" | b?'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'])')
    |(?P<space>\s+)
    |(?P<word>\w+)
    |(?P<other>.)""", re.S | re.X)


def tokens(source):
    at = 0
    while at < len(source):
        found = TOKEN.match(source, at)
        at = found.end()
        if found["block"]:
            depth = 1 # they nest
            while depth:
                mark = re.compile(r"/\*|\*/").search(source, at)
                if not mark:
                    return
                depth += 1 if mark.group() == "/*" else -1
                at = mark.end()
        elif not found["line"] and not found["space"]:
            yield found.group()


def main():
    name = sys.argv[1]
    words = list(tokens(sys.stdin.read()))
    for i in range(len(words) - 2):
        if words[i:i + 3] != ["const", name, ":"]:
            continue
        depth, end = 0, None
        for k in range(i, len(words)):
            depth += (words[k] in ("(", "[", "{")) - (words[k] in (")", "]", "}"))
            if words[k] == ";" and depth == 0:
                end = k
                break
        if end is None:
            sys.exit(f"rust-constant: {name} does not end")
        value = words[i:end + 1]
        kept = [w for w, after in zip(value, value[1:] + [""]) if not (w == "," and after in (")", "]", "}"))]
        print(" ".join(kept).replace("\n", "\\n"))


main()
