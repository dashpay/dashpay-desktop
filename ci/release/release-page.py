#!/usr/bin/env python3
"""The text of a stable release's page, from its pre-release to Latest (docs/release/STABLE-SIGNING.md).

  release-page.py under-test vX.Y.Z                    put the notice of an untested version at the top
  release-page.py promoted vX.Y.Z --record FILE        take that notice out and add why the version became Latest
  release-page.py taken-back vX.Y.Z --reason TEXT [--use vA.B.C]   put a warning at the top
  release-page.py state                                print under-test, taken-back, promoted (it has the gate's
                                                       record) or released (none of these: the older way)

Reads the page on stdin and writes it to stdout. The notices stand between markers, so that they can be found again.
Refuses a page GitHub would refuse (over 125,000 characters), and for a version under test one that leaves no room for
what is added later. Taking a version back never fails for that: the end of the old text goes instead.
"""
import argparse
import re
import sys

LIMIT = 125_000
# What a version under test keeps free: the promotion adds its record, and taking it back a warning.
ROOM = 4_000
RELEASES = "https://github.com/dashpay/dashpay-desktop/releases"


def block(name, text):
    return f"<!-- {name} -->\n{text}\n<!-- /{name} -->\n\n"


def find(name, page):
    return re.findall(rf"^<!-- {name} -->\n.*?^<!-- /{name} -->\n\n?", page, re.S | re.M)


def state(page):
    if find("taken-back", page):
        return "taken-back"
    if find("under-test", page):
        return "under-test"
    return "promoted" if find("promotion-record", page) else "released"


def shorten(page, limit):
    if len(page) <= limit:
        return page
    note = "\n\n(The end of this page was cut to make room for the warning at the top.)\n"
    return page[:limit - len(note)].rsplit("\n", 1)[0] + note


def quote(text):
    # One line, with nothing that opens a tag, a comment or a mention.
    return re.sub(r"\s+", " ", text).replace("<", "&lt;").replace("@", "@<!-- -->").strip()


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = parser.add_subparsers(dest="do", required=True)
    for name in ("under-test", "promoted", "taken-back"):
        p = sub.add_parser(name)
        p.add_argument("tag")
        if name == "promoted":
            p.add_argument("--record", required=True)
        if name == "taken-back":
            p.add_argument("--reason", required=True)
            p.add_argument("--use")
    sub.add_parser("state")
    args = parser.parse_args()
    page = sys.stdin.read().replace("\r\n", "\n")
    now = state(page)
    if args.do == "state":
        print(now)
        return
    if not re.fullmatch(r"v\d+\.\d+\.\d+", args.tag):
        sys.exit(f"release-page: {args.tag!r} is not a stable version")
    if args.do == "under-test":
        if now != "released":
            sys.exit(f"release-page: the page is {now} already")
        page = block("under-test", (
            "> [!WARNING]\n"
            f"> **Pre-release under test: {args.tag} is not released yet.** Its files are final and signed, but the tests of the\n"
            "> installed app have not passed yet, or did not pass. Installed copies are not offered this version.\n"
            f"> For your wallet, use the [latest release]({RELEASES}/latest).")) + page
    elif args.do == "promoted":
        if now != "under-test" or len(find("under-test", page)) != 1:
            sys.exit(f"release-page: the page is {now}, not that of one version under test")
        with open(args.record, encoding="utf-8") as f:
            record = f.read().strip()
        page = page.replace(find("under-test", page)[0], "", 1).rstrip("\n") + "\n\n" + record + "\n"
    else:
        for old in find("taken-back", page) + find("under-test", page):
            page = page.replace(old, "", 1)
        use = f" Use [{args.use}]({RELEASES}/tag/{args.use}) instead." if args.use else ""
        warning = block("taken-back", (
            "> [!CAUTION]\n"
            f"> **Do not use {args.tag}: it was taken back.** {quote(args.reason[:1500])}\n"
            f"> Installed copies don't find it any more. If yours still offers it, restart the app instead of installing it.{use}\n"
            "> If you already run it, stay on it until the next version is out: an older app may not open the wallet it wrote."))
        page = warning + shorten(page, LIMIT - 1_000 - len(warning))
    limit = LIMIT - ROOM if args.do == "under-test" else LIMIT
    if len(page) > limit:
        sys.exit(f"release-page: the page would have {len(page)} characters, over {limit} (GitHub takes {LIMIT}"
                 + (f"; {ROOM} stay free for the promotion's record)" if limit < LIMIT else ")"))
    sys.stdout.write(page)


if __name__ == "__main__":
    main()
