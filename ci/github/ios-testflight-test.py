#!/usr/bin/env python3
"""The TestFlight workflows and ci/github/ios-testflight-asc.mjs, against a stand-in for App Store Connect.

  python3 -I ci/github/ios-testflight-test.py

It needs node, openssl and PyYAML, and no credentials: the key is made here and the stand-in is on 127.0.0.1.
"""

import http.server
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import threading
import unittest
import urllib.parse

import yaml

ROOT = Path(__file__).resolve().parents[2]
ASC = ROOT / "ci/github/ios-testflight-asc.mjs"
LINK = "https://testflight.apple.com/join/abcd1234"
TEMP = tempfile.TemporaryDirectory()
KEY = Path(TEMP.name) / "key.p8"
subprocess.run(["openssl", "genpkey", "-algorithm", "EC", "-pkeyopt", "ec_paramgen_curve:P-256", "-out", str(KEY)],
               check=True, capture_output=True)
IN_REVIEW = ("WAITING_FOR_BETA_REVIEW", "IN_BETA_REVIEW")


def steps(workflow, job):
    doc = yaml.load((ROOT / ".github/workflows" / workflow).read_text(), Loader=yaml.BaseLoader)
    return doc, {s["name"]: s for s in doc["jobs"][job]["steps"] if "name" in s}


class Apple:
    """What App Store Connect does with a build, as far as the script can see it."""

    def __init__(self):
        self.builds, self.writes, self.faults = [], [], {}
        self.groups = [
            {"id": "int", "name": "DashPay Desktop Internal", "isInternalGroup": True, "hasAccessToAllBuilds": False},
            {"id": "other", "name": "Others", "isInternalGroup": False, "publicLinkEnabled": True,
             "publicLink": "https://testflight.apple.com/join/ABCD1234"},
            {"id": "ext", "name": "Name nobody may rely on", "isInternalGroup": False, "publicLinkEnabled": True,
             "publicLink": LINK},
        ]
        self.review = "WAITING_FOR_BETA_REVIEW"  # the state a submission leads to
        self.hide_reviews = False

    def add(self, number, version="1.0.3", external="READY_FOR_BETA_SUBMISSION", processing="VALID", groups=(), notes=None,
            notify=False, internal="READY_FOR_BETA_TESTING", expired=False):
        same = sum(b["number"] == str(number) for b in self.builds)
        build = {"id": f"b{number}" + "x" * same, "number": str(number), "version": version, "external": external, "notes": notes,
                 "processing": processing, "groups": set(groups), "notify": notify, "internal": internal, "expired": expired}
        self.builds.append(build)
        return build

    def settle(self, build):
        if build["external"] == "BETA_APPROVED" and build["notify"] and "ext" in build["groups"]:
            build["external"] = "IN_BETA_TESTING"

    def approve(self, build):
        build["external"] = "BETA_APPROVED"
        self.settle(build)

    def by_id(self, ident):
        return next(b for b in self.builds if b["id"] == ident)

    def get(self, path, query):
        if path == "/v1/apps":
            return 200, {"data": [{"id": "app", "attributes": {"name": "App", "bundleId": "org.dash.wallet.mobile", "sku": "s"}}]}
        if path == "/v1/bundleIds":
            return 200, {"data": []}
        if path == "/v1/builds":
            found = list(self.builds)
            one = {"filter[version]": "number", "filter[preReleaseVersion.version]": "version", "filter[id]": "id"}
            for name, field in one.items():
                if name in query:
                    found = [b for b in found if b[field] == query[name]]
            if query.get("filter[expired]") == "false":
                found = [b for b in found if not b["expired"]]
            if "filter[betaGroups]" in query:
                found = [b for b in found if query["filter[betaGroups]"] in b["groups"]]
            if "filter[betaAppReviewSubmission.betaReviewState]" in query:
                found = [b for b in found if b["external"] in IN_REVIEW and not self.hide_reviews]
            found = found[::-1][: int(query["limit"])]
            return 200, {
                "data": [{"type": "builds", "id": b["id"], "attributes": {
                    "version": b["number"], "processingState": b["processing"], "expired": b["expired"],
                    "usesNonExemptEncryption": False}, "relationships": {
                        "preReleaseVersion": {"data": {"type": "preReleaseVersions", "id": b["version"]}},
                        "buildBetaDetail": {"data": {"type": "buildBetaDetails", "id": b["id"]}}}} for b in found],
                "included": [{"type": "preReleaseVersions", "id": b["version"], "attributes": {"version": b["version"]}}
                             for b in found]
                + [{"type": "buildBetaDetails", "id": b["id"], "attributes": {"externalBuildState": b["external"]}} for b in found]}
        if path in ("/v1/apps/app/betaGroups", "/v1/betaGroups"):
            groups = [g for g in self.groups if "filter[isInternalGroup]" not in query or not g["isInternalGroup"]]
            return 200, {"data": [{"type": "betaGroups", "id": g["id"], "attributes": g} for g in groups]}
        build = self.by_id(path.split("/")[3])
        if path.endswith("/buildBetaDetail"):
            return 200, {"data": {"type": "buildBetaDetails", "id": build["id"], "attributes": {
                "autoNotifyEnabled": build["notify"], "externalBuildState": build["external"], "internalBuildState": build["internal"]}}}
        if path.endswith("/betaBuildLocalizations"):
            texts = [{"id": build["id"], "attributes": {"locale": "en-US", "whatsNew": build["notes"]}}]
            return 200, {"data": [] if build["notes"] is None else texts}
        raise AssertionError(path)

    def write(self, method, path, body):
        data = body["data"]
        if path == "/v1/betaAppReviewSubmissions":
            build = self.by_id(data["relationships"]["build"]["data"]["id"])
            if any(b["external"] in IN_REVIEW and b["version"] == build["version"] and b is not build for b in self.builds):
                return 422, {"errors": [{"code": "ENTITY_UNPROCESSABLE.ANOTHER_BUILD_IN_REVIEW", "title": "Another build is in review",
                                         "detail": "Another build in the same train is already in beta review."}]}
            if build["external"] != "READY_FOR_BETA_SUBMISSION":
                return 422, {"errors": [{"code": "ENTITY_UNPROCESSABLE", "title": "Not ready", "detail": "Already submitted."}]}
            build["external"] = self.review
            self.settle(build)
            return 201, {"data": {}}
        if path.startswith("/v1/betaGroups/") and path.endswith("/relationships/builds"):
            for item in data:
                self.by_id(item["id"])["groups"].add(path.split("/")[3])
                self.settle(self.by_id(item["id"]))
            return 204, None
        if path == "/v1/betaBuildLocalizations":
            if data["type"] != "betaBuildLocalizations" or data["attributes"]["locale"] != "en-US":
                return 409, {"errors": [{"code": "ENTITY_ERROR", "title": "Wrong", "detail": "type or locale"}]}
            self.by_id(data["relationships"]["build"]["data"]["id"])["notes"] = data["attributes"]["whatsNew"]
            return 201, {}
        if path.startswith("/v1/betaBuildLocalizations/"):
            self.by_id(data["id"])["notes"] = data["attributes"]["whatsNew"]
            return 200, {}
        if path.startswith("/v1/buildBetaDetails/"):
            self.by_id(data["id"])["notify"] = data["attributes"]["autoNotifyEnabled"]
            return 200, {}
        if path == "/v1/buildBetaNotifications":
            self.by_id(data["relationships"]["build"]["data"]["id"])["external"] = "IN_BETA_TESTING"
            return 201, {}
        return 404, {"errors": [{"code": "NOT_FOUND", "title": method, "detail": path}]}

    def answer(self, method, target, body):
        url = urllib.parse.urlsplit(target)
        if method != "GET":
            self.writes.append(f"{method} {url.path}")
        fault = self.faults.get((method, url.path))
        if fault:
            status, applied = fault.pop(0)
            if applied:
                self.write(method, url.path, body)
            return status, {"errors": [{"code": "X", "title": "Try later", "detail": "busy"}]}
        if method == "GET":
            return self.get(url.path, dict(urllib.parse.parse_qsl(url.query)))
        return self.write(method, url.path, body)


class Case(unittest.TestCase):
    def setUp(self):
        self.apple = apple = Apple()

        class Handler(http.server.BaseHTTPRequestHandler):
            def handle_any(self):
                size = int(self.headers.get("Content-Length") or 0)
                status, body = apple.answer(self.command, self.path, json.loads(self.rfile.read(size)) if size else None)
                raw = b"" if body is None else json.dumps(body).encode()
                self.send_response(status)
                self.send_header("Content-Length", str(len(raw)))
                self.end_headers()
                self.wfile.write(raw)

            do_GET = do_POST = do_PATCH = do_DELETE = handle_any

            def log_message(self, *_):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)

    def env(self, **more):
        return {"PATH": os.environ["PATH"], "ASC_TEST_PORT": str(self.server.server_port), "ASC_POLL_SECONDS": "0.01",
                "ASC_KEY_PATH": str(KEY), "ASC_KEY_ID": "ABCDEFGHIJ", "ASC_ISSUER_ID": "issuer", "PUBLIC_LINK": LINK,
                "BUNDLE_ID": "org.dash.wallet.mobile", "BETA_GROUP": "DashPay Desktop Internal",
                "PROCESSING_TIMEOUT_MINUTES": "0.05", **more}

    def asc(self, mode, ok=True, **more):
        done = subprocess.run(["node", str(ASC), mode], env=self.env(**more), capture_output=True, text=True, timeout=60)
        self.assertEqual(done.returncode == 0, ok, done.stdout + done.stderr)
        return done.stdout

    def post(self, number, version="1.0.3", **more):
        return self.asc("post", APP_VERSION=version, BUILD_NUMBER=str(number), **more)

    def submissions(self):
        return self.apple.writes.count("POST /v1/betaAppReviewSubmissions")


class Testers(Case):
    def test_review_needed(self):
        build = self.apple.add(10003001)
        out = self.post(10003001)
        self.assertIn("Internal group: `DashPay Desktop Internal: has the build`", out)
        self.assertIn("waiting for Apple's review; testers get it once Apple approves it", out)
        self.assertEqual((build["groups"], build["notify"], build["external"]), ({"int", "ext"}, True, "WAITING_FOR_BETA_REVIEW"))
        self.apple.approve(build)
        self.assertEqual(build["external"], "IN_BETA_TESTING")

    def test_approved_at_once(self):
        self.apple.review = "BETA_APPROVED"
        self.apple.add(10003002)
        self.assertIn("testers have it", self.post(10003002))
        self.assertNotIn("POST /v1/buildBetaNotifications", self.apple.writes)

    def test_already_approved_but_not_started(self):
        build = self.apple.add(10003001, external="BETA_APPROVED")
        self.apple.settle = lambda _: None
        self.assertIn("testers have it", self.post(10003001))
        self.assertEqual((self.submissions(), build["external"]), (0, "IN_BETA_TESTING"))

    def test_approved_and_never_started_fails_without_a_second_notice(self):
        self.apple.add(10003001, external="BETA_APPROVED", groups={"int", "ext"}, notify=True)
        self.assertIn("did not start the test", self.asc("latest", ok=False))
        self.assertNotIn("POST /v1/buildBetaNotifications", self.apple.writes)

    def test_a_lost_notice_is_sent_by_a_repeated_run(self):
        build = self.apple.add(10003001, external="BETA_APPROVED")
        self.apple.settle = lambda _: None
        self.apple.faults = {("POST", "/v1/buildBetaNotifications"): [(503, False)]}
        self.assertIn("-> 503", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))
        self.assertIn("testers have it", self.post(10003001))
        self.assertEqual(build["external"], "IN_BETA_TESTING")

    def test_a_refused_text_does_not_hold_the_build(self):
        build = self.apple.add(10003001, notes="")
        self.apple.faults = {("PATCH", "/v1/betaBuildLocalizations/b10003001"): [(409, False)]}
        self.assertIn("**FAILED:** What to Test: PATCH", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))
        self.assertEqual((build["groups"], build["external"]), ({"int", "ext"}, "WAITING_FOR_BETA_REVIEW"))

    def test_repeated_runs_change_nothing(self):
        for state, words in (("WAITING_FOR_BETA_REVIEW", "waiting for Apple's review"), ("IN_BETA_REVIEW", "waiting for Apple's review"),
                             ("IN_BETA_TESTING", "testers have it")):
            with self.subTest(state):
                self.apple.builds, self.apple.writes = [], []
                self.apple.add(10003001, external=state, groups={"int", "ext"}, notify=True, notes="Kept")
                self.assertIn(words, self.asc("latest", KEEP_NOTES="true"))
                self.assertEqual(self.apple.writes, [])

    def test_another_build_of_the_version_is_in_review(self):
        older = self.apple.add(10003001, external="IN_BETA_REVIEW", groups={"int", "ext"}, notify=True)
        newer = self.apple.add(10003002)
        out = self.post(10003002)
        self.assertIn("waiting for Apple's review of build 10003001", out)
        self.assertEqual((self.submissions(), newer["groups"], older["expired"]), (0, {"int"}, False))
        self.asc("latest", KEEP_NOTES="true")
        self.assertEqual(self.submissions(), 0)
        self.apple.approve(older)
        self.apple.review = "BETA_APPROVED"
        self.assertIn("testers have it", self.asc("latest", KEEP_NOTES="true"))
        self.assertEqual((newer["external"], older["external"], older["expired"]), ("IN_BETA_TESTING", "IN_BETA_TESTING", False))

    def test_another_review_starts_in_between(self):
        self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.hide_reviews = True
        self.assertIn("the newest build is submitted next, by itself", self.post(10003002))

    def test_a_review_of_another_version_does_not_hold_it(self):
        self.apple.add(10002999, version="1.0.2", external="IN_BETA_REVIEW")
        self.apple.add(10003001)
        self.assertIn("testers get it once Apple approves it", self.post(10003001))
        self.assertEqual(self.submissions(), 1)

    def test_an_older_build_does_not_take_the_review(self):
        self.apple.add(10003001)
        self.apple.add(10003002, processing="PROCESSING")
        self.assertIn("get the newer build 10003002", self.post(10003001))
        self.assertEqual(self.submissions(), 0)

    def test_no_group_or_link_off_fails_after_the_internal_group(self):
        for change, words in ((lambda: self.apple.groups.pop(), "no external group has the public link"),
                              (lambda: self.apple.groups[-1].update(publicLinkEnabled=False), "public link is switched off")):
            with self.subTest(words):
                self.apple.__init__()
                build = self.apple.add(10003001)
                change()
                out = self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001")
                self.assertIn(words, out)
                self.assertEqual(build["groups"], {"int"})
                self.assertNotIn("POST /v1/betaGroups", self.apple.writes)

    def test_builds_testers_cannot_get_fail(self):
        for state in ("BETA_REJECTED", "EXPIRED", "MISSING_EXPORT_COMPLIANCE", "PROCESSING_EXCEPTION", "SOMETHING_NEW"):
            with self.subTest(state):
                self.apple.builds = []
                self.apple.add(10003001, external=state)
                self.assertIn(f"Apple says {state}", self.asc("latest", ok=False))
        self.apple.builds = []
        self.apple.add(10003001, processing="INVALID")
        self.assertIn("finished processing as INVALID", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))

    def test_a_refused_build_does_not_answer_for_the_next_upload(self):
        refused = self.apple.add(10003001, processing="INVALID")
        named = {"APP_VERSION": "1.0.3", "BUILD_NUMBER": "10003001", "REFUSED_BUILD_ID": refused["id"]}
        self.assertEqual(self.asc("uploaded", **named), f"false{refused['id']}\n")
        self.assertIn("still missing", self.asc("post", ok=False, **named))
        threading.Timer(0.7, lambda: self.apple.add(10003001)).start()
        self.assertIn("testers get it once Apple approves it", self.asc("post", **named))
        # A repeated run finds the accepted build, uploads nothing and remembers nothing.
        self.assertEqual(self.asc("uploaded", APP_VERSION="1.0.3", BUILD_NUMBER="10003001"), "true\n")
        self.assertIn("waiting for Apple's review", self.post(10003001))
        self.apple.builds = [refused, self.apple.add(10003001, processing="INVALID")]
        self.assertIn("finished processing as INVALID", self.asc("post", ok=False, **named))

    def test_apple_is_busy(self):
        group = "/v1/betaGroups/ext/relationships/builds"
        self.apple.add(10003001)
        self.apple.faults = {("GET", "/v1/apps"): [(429, False), (503, False)], ("GET", "/v1/builds"): [(500, False)],
                             ("POST", group): [(429, False)], ("POST", "/v1/betaAppReviewSubmissions"): [(504, True)]}
        self.assertIn("testers get it once Apple approves it", self.post(10003001))
        self.assertFalse(any(self.apple.faults.values()))

    def test_apple_stays_busy(self):
        self.apple.add(10003001)
        self.apple.faults = {("POST", "/v1/betaAppReviewSubmissions"): [(503, False)] * 5}
        self.assertIn("-> 503", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))

    def test_a_refused_submission_fails(self):
        self.apple.add(10003001)
        self.apple.faults = {("POST", "/v1/betaAppReviewSubmissions"): [(422, False)]}
        self.assertIn("-> 422 Try later", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))

    def test_latest_takes_the_highest_number(self):
        self.apple.add(10003001)
        self.apple.add(10002999, version="1.0.2")
        self.apple.add(10004001, version="1.0.4", expired=True)
        self.assertIn("Build number: `10003001`", self.asc("latest"))
        self.apple.add(10003002, processing="PROCESSING")
        self.assertIn("still processing build 10003002", self.asc("latest"))

    def test_preflight_changes_nothing(self):
        self.apple.add(10002001, version="1.0.2", external="IN_BETA_TESTING", groups={"ext"})
        self.apple.add(10002003, version="1.0.2", external="IN_BETA_REVIEW")
        out = self.asc("preflight")
        self.assertIn("In the group: `1.0.2 (10002001): IN_BETA_TESTING`", out)
        self.assertIn("In review: `1.0.2 (10002003): IN_BETA_REVIEW`", out)
        self.assertNotIn("Name nobody may rely on", out)
        self.assertEqual(self.apple.writes, [])

    def test_denied_names_are_withheld(self):
        self.apple.add(10003001)
        out = self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001", WHAT_TO_TEST="by Some Body", SIGNING_NAME_DENYLIST="some body")
        self.assertNotIn("Some Body", out)
        self.assertIsNone(self.apple.builds[0]["notes"])


class Notes(Case):
    def notes(self, version, **more):
        self.apple.builds = []
        build = self.apple.add(10003001, version=version)
        self.post(10003001, version=version, **more)
        return build["notes"]

    def test_highlights_without_markup(self):
        text = self.notes("1.0.2")
        self.assertTrue(text.startswith("New in 1.0.2:\n• A wallet is checked against the chain when it opens: "), text)
        self.assertNotRegex(text, r"\*\*|`|<!--|\]\(|#\d|Windows")

    def test_a_version_without_highlights(self):
        self.assertRegex(self.notes("99.0.0"), r"^Version 99\.0\.0 has fixes and improvements\.")

    def test_the_text_is_created_once_and_then_changed(self):
        build = self.apple.add(10003001)
        self.post(10003001, WHAT_TO_TEST="First")
        self.assertEqual((build["notes"], self.apple.writes[0]), ("First", "POST /v1/betaBuildLocalizations"))
        self.apple.writes = []
        self.post(10003001, KEEP_NOTES="true")
        self.assertEqual((build["notes"], self.apple.writes), ("First", []))
        self.post(10003001, WHAT_TO_TEST="Second")
        self.assertEqual((build["notes"], self.apple.writes), ("Second", ["PATCH /v1/betaBuildLocalizations/b10003001"]))

    def test_a_given_text_wins(self):
        self.assertEqual(self.notes("1.0.2", WHAT_TO_TEST="Try this"), "Try this")


class Workflow(Case):
    def guard(self, named, ref, upload, compared):
        with tempfile.TemporaryDirectory() as temp:
            gh = Path(temp) / "gh"
            gh.write_text(f"#!/bin/sh\n[ \"$2\" = repos/o/r/compare/main...abc ] && echo {compared}\n")
            gh.chmod(0o755)
            return subprocess.run(["bash", "-c", named["Ref guard"]["run"]], capture_output=True, env={
                "PATH": f"{temp}:{os.environ['PATH']}", "GITHUB_REF": ref, "GITHUB_REF_NAME": ref, "UPLOAD": upload,
                "GITHUB_REPOSITORY": "o/r", "GITHUB_SHA": "abc"}).returncode == 0

    def test_a_tag_must_be_on_main(self):
        _, named = steps("ios-testflight.yml", "build")
        for compared, want in (("behind", True), ("identical", True), ("ahead", False), ("diverged", False), ("", False)):
            with self.subTest(compared):
                self.assertEqual(self.guard(named, "refs/tags/v1.0.3", "true", compared), want)

    def test_only_release_tags_upload(self):
        doc, named = steps("ios-testflight.yml", "build")
        globs = [re.compile(g.replace(".", r"\.")) for g in doc["on"]["push"]["tags"]]
        for ref, upload, want in (
            ("refs/tags/v1.0.3", "true", True), ("refs/tags/v1.0.3-rc.12", "true", True), ("refs/heads/main", "false", True),
            ("refs/heads/main", "true", False), ("refs/heads/main", "", False), ("refs/heads/feat/x", "false", False),
            ("refs/tags/v1.0", "true", False), ("refs/tags/v1.0.3-signcheck.1", "true", False), ("refs/tags/v0.0.0-rel1", "true", False),
            ("refs/tags/v0.1.0-dev.102+4f2f03d", "true", False), ("refs/tags/v1.0.3-rc.1x", "true", False),
            ("refs/tags/v1.0.3-rc.", "true", False), ("refs/tags/xv1.0.3", "true", False), ("refs/tags/continuous", "true", False),
        ):
            with self.subTest(ref=ref, upload=upload):
                self.assertEqual(self.guard(named, ref, upload, "behind"), want)
                if ref.startswith("refs/tags/"):
                    self.assertEqual(any(g.fullmatch(ref.removeprefix("refs/tags/")) for g in globs), want)

    def test_a_dry_run_writes_nothing(self):
        doc, named = steps("ios-testflight.yml", "sign")
        self.assertEqual(doc["env"]["UPLOAD"], "${{ github.event_name == 'push' || "
                         "(github.event_name == 'workflow_dispatch' && inputs.dry_run == false) }}")
        self.assertEqual(doc["on"]["workflow_dispatch"]["inputs"]["dry_run"]["default"], "true")
        for name in ("Upload to TestFlight", "Internal and public testers"):
            self.assertEqual(named[name]["if"], "${{ env.UPLOAD == 'true' }}")

    def test_the_signing_secrets_stay_in_the_sign_job(self):
        doc, _ = steps("ios-testflight-testers.yml", "testers")
        self.assertEqual(set(re.findall(r"secrets\.(\w+)", json.dumps(doc))), {
            "APP_STORE_CONNECT_API_KEY_ID", "APP_STORE_CONNECT_API_ISSUER_ID", "APP_STORE_CONNECT_API_PRIVATE_KEY_BASE64",
            "SIGNING_NAME_DENYLIST"})
        doc, _ = steps("ios-testflight.yml", "sign")
        self.assertEqual([n for n, job in doc["jobs"].items() if "secrets." in json.dumps(job)], ["sign"])

    def upload(self, altool, ok=True, wait=None):
        _, named = steps("ios-testflight.yml", "sign")
        script = named["Upload to TestFlight"]["run"]
        if wait is not None:
            self.assertIn("WAIT_MINUTES=10", script)
            script = script.replace("WAIT_MINUTES=10", f"WAIT_MINUTES={wait}")
        with tempfile.TemporaryDirectory() as temp:
            temp = Path(temp)
            (temp / "xcrun").write_text(f"#!/bin/sh\necho called >> {temp}/calls\n{altool}\n")
            (temp / "xcrun").chmod(0o755)
            done = subprocess.run(["bash", "-c", script], cwd=ROOT, capture_output=True, text=True, timeout=60, env=self.env(
                PATH=f"{temp}:{os.environ['PATH']}", SHORT_VERSION="1.0.3", BUILD_NUMBER="10003001", IPA="x.ipa",
                ASC_KEYS_DIR=str(temp), GITHUB_STEP_SUMMARY=str(temp / "summary"), GITHUB_ENV=str(temp / "env")))
            if (temp / "calls").exists():
                refused = self.apple.builds[0] if self.apple.builds else None
                known = refused["id"] if refused and refused["processing"] == "INVALID" and refused["version"] == "1.0.3" else ""
                self.assertEqual((temp / "env").read_text(), f"REFUSED_BUILD_ID={known}\n")
            self.assertEqual(done.returncode == 0, ok, done.stdout + done.stderr)
            return (temp / "calls").exists(), done.stdout + done.stderr

    def test_an_uploaded_build_is_not_uploaded_again(self):
        self.assertTrue(self.upload("exit 0")[0])
        build = self.apple.add(10003001, processing="PROCESSING")
        self.assertFalse(self.upload("exit 1")[0])
        build["processing"] = "VALID"
        self.assertFalse(self.upload("exit 1")[0])
        build["expired"] = True
        self.assertFalse(self.upload("exit 1")[0])
        self.assertIn("the build of a new release tag", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))
        build["processing"], build["expired"] = "INVALID", False
        self.assertTrue(self.upload("exit 0")[0])
        build["processing"], build["version"] = "VALID", "1.0.2"
        self.assertTrue(self.upload("exit 0")[0])

    def test_a_failed_upload(self):
        self.assertIn("does not have the build", self.upload("exit 1", ok=False, wait=0)[1])
        threading.Timer(1, lambda: self.apple.add(10003001, processing="PROCESSING")).start()
        self.assertTrue(self.upload("exit 1", wait=1)[0])

    def test_no_upload_while_apple_does_not_answer(self):
        self.apple.faults = {("GET", "/v1/builds"): [(503, False)] * 5}
        called, out = self.upload("exit 0", ok=False)
        self.assertFalse(called)
        self.assertIn("-> 503", out)


class Issue(unittest.TestCase):
    def run_script(self, result, open_titles):
        with tempfile.TemporaryDirectory() as temp:
            gh = Path(temp) / "gh"
            listed = json.dumps([{"number": 7, "title": t} for t in open_titles])
            gh.write_text(f"#!/bin/sh\necho \"$1 $2\" >> {temp}/log\n[ \"$2\" = list ] && echo '{listed}'\nexit 0\n")
            gh.chmod(0o755)
            subprocess.run([str(ROOT / "ci/github/ios-testflight-issue.sh"), result, "S", "The build", "https://x"], check=True,
                           capture_output=True, env={"PATH": f"{temp}:{os.environ['PATH']}", "GH_REPO": "o/r"})
            return [line for line in (Path(temp) / "log").read_text().split("\n") if line and line != "issue list"]

    def test_one_issue_while_it_fails(self):
        self.assertEqual(self.run_script("failure", []), ["issue create"])
        self.assertEqual(self.run_script("skipped", ["Nightly failure: other"]), ["issue create"])
        self.assertEqual(self.run_script("failure", ["Nightly failure: S"]), [])
        self.assertEqual(self.run_script("success", ["Nightly failure: S"]), ["issue close"])
        self.assertEqual(self.run_script("success", []), [])


if __name__ == "__main__":
    unittest.main()
