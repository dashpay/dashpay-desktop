#!/usr/bin/env python3
"""Seconds per desktop spec from the job logs of full Chromium runs (playwright.yml), as playwright-seconds.txt.

  gh api --allow-escape-sequences repos/dashpay/dashpay-desktop/actions/jobs/<id>/logs > <run>/shard-1.log   (each shard)
  python3 -I ci/github/playwright-seconds.py */shard-*.log > new && mv new ci/github/playwright-seconds.txt

The logs of a folder are one run. Take the last three: a spec counts with its median, because one run also measures how
fast each shard's machine was.
"""

import collections
import pathlib
import re
import statistics
import sys

TEST = re.compile(r"\[chromium\] › (e2e/[^:]+\.spec\.ts):\d+:\d+ › .*\((\d+(?:\.\d+)?)(ms|s|m)\)\s*$")
SKIPPED = re.compile(r"\s-\s+\d+ \[chromium\] › (e2e/[^:]+\.spec\.ts):\d+:\d+ › ")
UNIT = {"ms": 0.001, "s": 1, "m": 60}
HEADER = """\
# Seconds each desktop spec takes in Chromium on a CI runner, for playwright-files.sh to share out the shards. A spec
# that is not here counts by its size, and one whose tests all skip as 0. Only the balance depends on this file, never which specs run. To refresh it:
# ci/github/playwright-seconds.py."""

runs = collections.defaultdict(collections.Counter)
for log in map(pathlib.Path, sys.argv[1:]):
    seconds = runs[log.parent]
    for line in log.read_text(encoding="utf-8", errors="replace").splitlines():
        text = re.sub(r"\x1b\[[0-9;]*m", "", line)
        if match := TEST.search(text):
            seconds[match[1]] += float(match[2]) * UNIT[match[3]]
        elif match := SKIPPED.search(text):
            seconds[match[1]] += 0
if not runs or not all(any(seconds.values()) for seconds in runs.values()):
    sys.exit("playwright-seconds: no Chromium test in these logs")
print(HEADER)
for spec in sorted(set().union(*runs.values())):
    spent = statistics.median(seconds[spec] for seconds in runs.values() if spec in seconds)
    print(max(1, round(spent)) if spent else 0, spec)
