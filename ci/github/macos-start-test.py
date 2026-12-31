#!/usr/bin/env python3
"""Tests macos-start.yml and ci/github/macos-start.sh, with a stand-in for GitHub. Needs PyYAML and jq."""

import json
import os
import pathlib
import re
import subprocess
import tempfile
import unittest

import yaml

ROOT = pathlib.Path(__file__).resolve().parents[2]
DMG = {"name": "dashpay-desktop-1.0.3-rc.4-macos-universal.dmg", "state": "uploaded"}


def workflow(name):
    return yaml.load((ROOT / ".github/workflows" / name).read_text(), Loader=yaml.BaseLoader)


class Published(unittest.TestCase):
    def check(self, tag="v1.0.3-rc.4", assets=(DMG,), error="", event="workflow_run"):
        """The exit code and what was written; assets=None: no such release."""
        with tempfile.TemporaryDirectory() as temp:
            temp = pathlib.Path(temp)
            if assets is None:
                error = "gh: Not Found (HTTP 404)"
            (temp / "answer").write_text(json.dumps({"assets": list(assets or ())}))
            (temp / "gh").write_text(f"""#!/bin/sh
echo "$2" >> {temp}/asked
[ -z "$ERROR" ] || {{ echo '{{"message":"no"}}'; echo "$ERROR" >&2; exit 1; }}
jq -r "$4" {temp}/answer
""")
            (temp / "gh").chmod(0o755)
            done = subprocess.run([str(ROOT / "ci/github/macos-start.sh")], capture_output=True, text=True, timeout=60, env={
                "PATH": f"{temp}:{os.environ['PATH']}", "GITHUB_REPOSITORY": "o/r", "GITHUB_OUTPUT": str(temp / "out"),
                "GITHUB_EVENT_NAME": event, "RETRY_SECONDS": "0", "TAG": tag, "ERROR": error})
            read = lambda name: (temp / name).read_text().splitlines() if (temp / name).exists() else []
            self.asked = read("asked")
            return done.returncode, read("out")

    def test_a_published_candidate_is_opened(self):
        self.assertEqual(self.check(), (0, ["go=true"]))
        self.assertEqual(self.asked, ["repos/o/r/releases/tags/v1.0.3-rc.4"])

    def test_nothing_else_is(self):
        for name, case in {
            "a run that published nothing": {"assets": None},
            "a release without a disk image": {"assets": [{**DMG, "name": "SHA256SUMS"}]},
            "a disk image that is still going up": {"assets": [{**DMG, "state": "starter"}]},
            "a stable version": {"tag": "v1.0.3"},
        }.items():
            with self.subTest(name):
                self.assertEqual(self.check(**case), (0, ["go=false"]))
                self.assertEqual(self.check(**case, event="workflow_dispatch"), (1, []))

    def test_no_answer_from_github_is_a_failure(self):
        self.assertEqual(self.check(error="gh: busy (HTTP 503)"), (1, []))
        self.assertEqual(len(self.asked), 3)


class Workflow(unittest.TestCase):
    doc = workflow("macos-start.yml")
    called = workflow("macos-qa.yml")

    def test_it_opens_the_published_app_on_both_macs(self):
        self.assertEqual(self.doc["on"]["workflow_run"], {"workflows": ["Release"], "types": ["completed"]})
        job = self.doc["jobs"]["open"]
        self.assertEqual(job["uses"], "./.github/workflows/macos-qa.yml")
        self.assertEqual(job["strategy"], {"fail-fast": "false", "matrix": {"mac": ["intel", "arm64"]}})
        self.assertEqual(job["with"], {"tag": "${{ needs.check.outputs.tag }}", "sha": "${{ needs.check.outputs.sha }}",
                                       "mac": "${{ matrix.mac }}", "only": "welcome"})
        self.assertEqual(job["permissions"], self.called["permissions"])
        self.assertEqual(set(self.called["on"]["workflow_call"]["inputs"]) - set(job["with"]), {"theme"})

    def test_it_takes_no_turn_of_the_app_tests(self):
        group = self.called["concurrency"]["group"]
        self.assertIn("inputs.only == 'welcome' && format('macos-start-{0}-{1}', github.run_id, inputs.mac)", group)
        self.assertTrue(group.endswith("|| 'macos-qa-testnet-fixture' }}"))
        # Neither step that runs then pays anything: `welcome` is a whole name for flow.sh, no part of another step's.
        flow = (ROOT / "ci/macos-qa/flow.sh").read_text()
        self.assertIn('! "$name" =~ ^(${DW_QA_ONLY})$', flow)
        self.assertRegex(flow, re.compile(r"^step welcome first-launch welcome$", re.M))

    def test_a_dropped_job_is_repeated_and_a_failure_is_reported(self):
        again, report = self.doc["jobs"]["again"], self.doc["jobs"]["report"]
        ran = "(needs.check.outputs.go == 'true' || (needs.check.result != 'success' && needs.check.result != 'skipped')) }}"
        self.assertEqual(" ".join(again["if"].split()),
                         "${{ always() && github.ref == 'refs/heads/main' && needs.open.result != 'success' && " + ran)
        self.assertEqual(" ".join(report["if"].split()),
                         "${{ always() && github.event_name == 'workflow_run' && needs.again.outputs.again != 'true' && " + ran)
        self.assertEqual(set(again["needs"]), {"check", "open"})
        self.assertEqual(set(report["needs"]), {"check", "open", "again"})
        self.assertEqual(again["steps"][-1]["env"]["REPEAT_AS"],
                         "${{ github.event_name == 'workflow_run' && 'macos-start' || 'macos-start-by-hand' }}")
        self.assertIn("contains(github.event.workflow_run.head_branch, '-rc.')", self.doc["jobs"]["check"]["if"])
        self.assertEqual(report["steps"][-1]["env"]["RESULT"],
                         "${{ needs.again.outputs.dropped == 'true' && 'dropped' || needs.open.result }}")
        # When the repeat itself can't start, the other workflow must name the same issue.
        source = re.search(r'"\$RESULT" "([^"]+)"', report["steps"][-1]["run"]).group(1)
        other = workflow("ios-testflight-again.yml")["jobs"]["report"]["steps"][-1]["env"]["SOURCE"]
        self.assertIn(f"inputs.event == 'macos-start' && '{source.replace(chr(39), chr(39) * 2)}'", other)

    def test_only_mains_scripts_run_and_no_secret_is_near(self):
        self.assertNotIn("secrets", json.dumps(self.doc["jobs"]))
        for job in self.doc["jobs"].values():
            for step in job.get("steps", ()):
                self.assertNotIn("${{", step.get("run", ""))
                self.assertNotIn("ref", step.get("with", {}))


if __name__ == "__main__":
    unittest.main()
