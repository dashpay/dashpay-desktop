#!/usr/bin/env python3
"""The TestFlight workflows and ci/github/ios-testflight-asc.mjs, against a stand-in for App Store Connect.

  python3 -I ci/github/ios-testflight-test.py

It needs node, openssl and PyYAML, and no credentials: the key is made here and the stand-in is on 127.0.0.1.
"""

import base64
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
        self.leaves_as = self.second_reason = None
        self.leaves_after = 0  # submissions refused after a withdrawal
        self.unlisted = self.approved_after_the_list = self.approved_by_fault = None
        self.approved_at_the_last_moment = self.approved_when_out = None
        self.served = set()  # builds that public testers could install at some time
        self.next_faults = {}  # start with the first fault
        self.testers = []  # of the group behind the public link
        self.usages = [
            {"dataPoints": [{"values": {"sessionCount": 4, "crashCount": 1}}, {"values": {"sessionCount": 2}}], "dimensions": {"betaTesters": {"data": "t1"}}},
            {"dataPoints": [{"values": {"sessionCount": 1}}]}, {"dataPoints": [{"values": {"sessionCount": 0}}]}, {}]
        self.links = {}
        self.refusal = {"code": "X", "title": "Try later", "detail": "busy"}
        self.later = None  # (n, build): the build shows up in the nth list of builds from now on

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
            self.served.add(build["id"])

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
            if self.later:
                self.later = (self.later[0] - 1, self.later[1])
                if self.later[0] == 0:
                    self.add(10003001, **self.later[1])
                    self.later = None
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
            elif self.unlisted:
                found = [b for b in found if b is not self.unlisted]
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
            if "filter[builds]" in query:
                groups = [g for g in groups if g["id"] in self.by_id(query["filter[builds]"])["groups"]]
            return 200, {"data": [{"type": "betaGroups", "id": g["id"], "attributes": g} for g in groups]}
        if "/metrics/" in path and "limit" in query and "groupBy" not in query:
            return 400, {"errors": [{"code": "PARAMETER_ERROR.INVALID", "title": "A parameter has an invalid value", "detail":
                                     "The parameter 'limit' can only be used together with 'groupBy' or 'filter' parameters"}]}
        if path == "/v1/betaGroups/ext/metrics/betaTesterUsages":
            if query.get("groupBy") != "betaTesters":
                return 400, {"errors": [{"code": "PARAMETER_ERROR.REQUIRED", "title": "A required parameter was not provided", "detail":
                                         "The parameter 'groupBy' or 'filter' is required but was not provided"}]}
            if query.get("period") != "P90D":
                return 400, {"errors": [{"code": "PARAMETER_ERROR.INVALID", "title": "Another period", "detail": str(query)}]}
            return 200, {"data": self.usages, "links": self.links if query["limit"] == "200" else {},
                "included": [{"type": "betaTesters", "id": "t1", "attributes": {"firstName": "Some", "email": "some@example.org"}}]}
        if path == "/v1/betaGroups/ext/betaTesters":
            asked = query["fields[betaTesters]"].split(",")
            return 200, {"data": [{"attributes": {name: t[name] for name in asked if name in t}} for t in self.testers],
                         "links": self.links if query["limit"] == "200" else {}}
        build = self.by_id(path.split("/")[3])
        if path.endswith("/metrics/betaBuildUsages"):
            return 200, {"data": [{"dataPoints": [{"values": {"installCount": 2, "sessionCount": 5}}, {"values": {"installCount": 1}}]}]}
        if path.endswith("/buildBetaDetail"):
            if build is self.approved_after_the_list:
                self.approve(build)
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
            others = [b for b in self.builds if b["external"] in IN_REVIEW and b["version"] == build["version"] and b is not build]
            leaving = self.leaves_after > 0 and any(b["expired"] for b in others)
            self.leaves_after -= leaving
            if leaving or any(not b["expired"] for b in others):
                errors = [{"code": "ENTITY_UNPROCESSABLE.ANOTHER_BUILD_IN_REVIEW", "title": "Another build is in review",
                           "detail": "Another build in the same train is already in beta review."}]
                if self.second_reason in ("beside", "wrapped"):
                    errors.append({"code": "ENTITY_UNPROCESSABLE.OTHER", "title": "Something else", "detail": "is missing"})
                if self.second_reason in ("wrapped", "none, but wrapped"):
                    errors = [{"code": "STATE_ERROR", "title": "Not now", "detail": "See inside", "meta": {"associatedErrors": {"/v1/x": errors}}}]
                return 422, {"errors": errors}
            if build["external"] != "READY_FOR_BETA_SUBMISSION":
                return 422, {"errors": [{"code": "ENTITY_UNPROCESSABLE", "title": "Not ready", "detail": "Already submitted."}]}
            build["external"] = self.review
            self.settle(build)
            return 201, {"data": {}}
        if path.startswith("/v1/builds/") and path.endswith("/relationships/betaGroups"):
            build, ids = self.by_id(path.split("/")[3]), {item["id"] for item in data}
            build["groups"] = build["groups"] | ids if method == "POST" else build["groups"] - ids
            self.settle(build)
            if build is self.approved_when_out and method == "DELETE":
                self.approve(build)
            return 204, None
        if path.startswith("/v1/builds/") and method == "PATCH":
            if self.approved_at_the_last_moment:
                self.approve(self.approved_at_the_last_moment)
            if data["attributes"] != {"expired": True}:
                return 409, {"errors": [{"code": "X", "title": "Wrong", "detail": "attributes"}]}
            self.by_id(data["id"])["expired"] = True
            self.by_id(data["id"])["external"] = self.leaves_as or self.by_id(data["id"])["external"]
            return 200, {}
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
            if fault[0] is None:
                fault.pop(0)
                return self.write(method, url.path, body)
            status, applied = fault.pop(0)
            self.faults.update(self.next_faults)
            self.next_faults = {}
            if self.approved_by_fault:
                self.approve(self.approved_by_fault)
            if applied:
                self.write(method, url.path, body)
            return status, {"errors": [self.refusal]}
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
    EXPIRE = "PATCH /v1/builds/b10003001"
    LEAVE = "DELETE /v1/builds/b10003001/relationships/betaGroups"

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

    def test_a_repeated_run_sends_a_lost_notice(self):
        build = self.apple.add(10003001, external="BETA_APPROVED")
        self.apple.settle = lambda _: None
        self.apple.faults = {("POST", "/v1/buildBetaNotifications"): [(503, False)]}
        self.assertIn("-> 503", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))
        self.assertIn("testers have it", self.post(10003001, KEEP_NOTES="true"))
        self.assertEqual(build["external"], "IN_BETA_TESTING")

    def test_approved_and_never_started_fails(self):
        self.apple.add(10003001, external="BETA_APPROVED", groups={"int", "ext"}, notify=True)
        self.apple.faults = {("POST", "/v1/buildBetaNotifications"): [(409, False)]}
        self.assertIn("did not start the test", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))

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
                self.assertIn(words, self.post(10003001, KEEP_NOTES="true"))
                self.assertEqual(self.apple.writes, [])

    def test_an_older_build_in_review_makes_way(self):
        for state in ("WAITING_FOR_BETA_REVIEW", "IN_BETA_REVIEW"):
            with self.subTest(state):
                self.apple.builds, self.apple.writes = [], []
                approved = self.apple.add(10003001, external="IN_BETA_TESTING", groups={"int", "ext"}, notify=True)
                older = self.apple.add(10003002, external=state, groups={"int", "ext"}, notify=True)
                newer = self.apple.add(10003003)
                out = self.post(10003003)
                self.assertIn("Withdrawn: `build 10003002 of 1.0.3, which was still in Apple's review`", out)
                self.assertIn("testers get it once Apple approves it", out)
                self.assertEqual((older["expired"], approved["expired"], newer["external"]), (True, False, "WAITING_FOR_BETA_REVIEW"))
                self.assertLess(self.apple.writes.index("POST /v1/betaGroups/int/relationships/builds"),
                                self.apple.writes.index("PATCH /v1/builds/b10003002"))

    def test_a_withdrawn_build_leaves_the_review_later(self):
        self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.leaves_after = 3
        self.assertIn("testers get it once Apple approves it", self.post(10003002))
        self.assertEqual((self.submissions(), self.apple.writes.count(self.EXPIRE)), (5, 1))

    def test_a_build_approved_between_two_tries_is_not_withdrawn(self):
        older = self.apple.add(10003001, external="IN_BETA_REVIEW", groups={"int", "ext"}, notify=True)
        self.apple.add(10003002)
        self.apple.faults = {("PATCH", "/v1/builds/b10003001"): [(503, False)]}
        self.apple.approved_by_fault = older
        self.assertNotIn("Withdrawn", self.post(10003002))
        self.assertEqual((older["expired"], older["external"], self.apple.writes.count(self.EXPIRE)), (False, "IN_BETA_TESTING", 1))

    def test_a_build_approved_at_the_last_moment_never_reached_public_testers(self):
        older = self.apple.add(10003001, external="IN_BETA_REVIEW", groups={"int", "ext"}, notify=True)
        self.apple.add(10003002)
        self.apple.approved_at_the_last_moment = older
        self.assertIn("Withdrawn: `build 10003001", self.post(10003002))
        self.assertTrue(older["expired"])
        self.assertNotIn(older["id"], self.apple.served)

    def test_a_build_that_cannot_leave_its_groups_is_not_withdrawn(self):
        older = self.apple.add(10003001, external="IN_BETA_REVIEW", groups={"int", "ext"}, notify=True)
        self.apple.add(10003002)
        self.apple.faults = {("DELETE", "/v1/builds/b10003001/relationships/betaGroups"): [(403, False)]}
        self.assertIn("from Apple's review did not go through: DELETE", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003002"))
        self.assertEqual((older["expired"], older["groups"], self.apple.writes.count(self.EXPIRE)), (False, {"int", "ext"}, 0))

    def test_a_build_that_cannot_go_back_is_reported(self):
        older = self.apple.add(10003001, external="IN_BETA_REVIEW", groups={"int", "ext"}, notify=True)
        self.apple.add(10003002)
        self.apple.approved_when_out = older
        self.apple.faults = {("POST", "/v1/builds/b10003001/relationships/betaGroups"): [(403, False)]}
        out = self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003002")
        self.assertIn("Putting it back into its external groups failed: POST", out)
        self.assertFalse(older["expired"])

    def test_a_withdrawal_seen_only_at_the_next_look(self):
        self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.faults = {("PATCH", "/v1/builds/b10003001"): [(503, True)]}
        self.apple.next_faults = {("GET", "/v1/builds"): [(503, False)] * 5}
        self.apple.leaves_as = "EXPIRED"
        self.assertIn("Withdrawn: `build 10003001 of 1.0.3", self.post(10003002))
        self.assertEqual(self.apple.writes.count(self.EXPIRE), 1)

    def test_two_reasons_withdraw_nothing(self):
        older = self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        for wrapped in (False, True):
            with self.subTest(wrapped=wrapped):
                self.apple.second_reason = "wrapped" if wrapped else "beside"
                self.assertIn("-> 422", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003002"))
                self.assertEqual((older["expired"], self.apple.writes.count(self.EXPIRE)), (False, 0))

    def test_a_wrapped_refusal_is_understood(self):
        self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.second_reason = "none, but wrapped"
        self.assertIn("Withdrawn: `build 10003001", self.post(10003002))

    def test_a_withdrawal_whose_answer_got_lost(self):
        self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.faults = {("PATCH", "/v1/builds/b10003001"): [(503, True)]}
        self.assertIn("Withdrawn: `build 10003001 of 1.0.3", self.post(10003002))
        self.assertEqual(self.apple.writes.count(self.EXPIRE), 1)

    def test_a_build_approved_in_the_meantime_is_not_withdrawn(self):
        older = self.apple.add(10003001, external="IN_BETA_REVIEW", groups={"int", "ext"}, notify=True)
        self.apple.add(10003002)
        self.apple.approved_after_the_list = older
        self.assertNotIn("Withdrawn", self.post(10003002))
        self.assertEqual((older["expired"], older["external"]), (False, "IN_BETA_TESTING"))
        self.assertNotIn(self.LEAVE, self.apple.writes)

    def test_a_build_approved_outside_its_groups_goes_back(self):
        older = self.apple.add(10003001, external="IN_BETA_REVIEW", groups={"int", "ext"}, notify=True)
        self.apple.add(10003002)
        self.apple.approved_when_out = older
        self.assertIn("Not withdrawn: `build 10003001 of 1.0.3: Apple was done with it", self.post(10003002))
        self.assertEqual((older["expired"], older["groups"], older["external"]), (False, {"int", "ext"}, "IN_BETA_TESTING"))

    def test_an_outcome_that_nobody_knows_is_not_green(self):
        self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.faults = {("PATCH", "/v1/builds/b10003001"): [(503, True)]}
        self.apple.next_faults = {("GET", "/v1/builds"): [(503, False)] * 10}
        self.apple.leaves_as = "NOT_APPLICABLE"
        self.assertIn("Whether it is expired after all is unknown", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003002"))

    def test_an_expiry_that_shows_late_is_a_withdrawal(self):
        self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.faults = {("PATCH", "/v1/builds/b10003001"): [(503, True)]}
        self.apple.next_faults = {("GET", "/v1/builds"): [(503, False)] * 5}
        self.apple.leaves_as = "NOT_APPLICABLE"
        self.assertIn("Withdrawn: `build 10003001", self.post(10003002))

    def test_only_an_older_build_is_withdrawn(self):
        newer = self.apple.add(10003002, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003001)
        self.apple.unlisted = newer
        self.assertIn("is not an older build of 1.0.3, so it stays", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))
        self.assertEqual((newer["expired"], self.submissions()), (False, 1))

    def test_nothing_is_withdrawn_for_a_build_that_is_not_valid(self):
        older = self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002, processing="INVALID")
        self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003002")
        self.assertFalse(older["expired"])

    def test_a_failed_withdrawal_is_said_and_changes_nothing(self):
        older = self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW", groups={"int", "ext"}, notify=True)
        newer = self.apple.add(10003002)
        self.apple.faults = {("PATCH", "/v1/builds/b10003001"): [(403, False)]}
        out = self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003002")
        self.assertRegex(out, r"the withdrawal of build 10003001 of 1\.0\.3 from Apple's review did not go through: PATCH .*\. It is not expired\.")
        self.assertNotIn("Withdrawn", out)
        self.assertEqual((older["expired"], older["groups"], newer["groups"], self.submissions()), (False, {"int", "ext"}, {"int"}, 1))

    def test_a_withdrawal_that_nobody_can_check_is_called_unknown(self):
        self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.faults = {("PATCH", "/v1/builds/b10003001"): [(403, True)]}
        self.apple.next_faults = {("GET", "/v1/builds"): [(503, False)] * 10}
        out = self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003002")
        self.assertIn("Whether it is expired after all is unknown", out)
        self.assertNotIn("is not expired", out)

    def test_a_build_that_apple_refuses_for_itself_withdraws_nothing(self):
        older = self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.faults = {("POST", "/v1/betaAppReviewSubmissions"): [(422, False)]}
        out = self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003002")
        self.assertIn("-> 422 Try later", out)
        self.assertEqual((older["expired"], self.apple.writes.count(self.EXPIRE)), (False, 0))

    def test_a_refusal_after_the_withdrawal_is_reported(self):
        older = self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.faults = {("POST", "/v1/betaAppReviewSubmissions"): [None, (422, False)]}
        out = self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003002")
        self.assertIn("Withdrawn: `build 10003001", out)
        self.assertIn("-> 422 Try later", out)
        self.assertTrue(older["expired"])

    def test_a_review_that_never_ends_is_reported(self):
        self.apple.add(10003001, external="WAITING_FOR_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.hide_reviews = True
        self.assertIn("Another build is in review", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003002"))
        self.assertEqual(self.submissions(), 6)

    def test_a_review_of_another_version_does_not_hold_it(self):
        other = self.apple.add(10002999, version="1.0.2", external="IN_BETA_REVIEW")
        self.apple.add(10003001)
        self.assertIn("testers get it once Apple approves it", self.post(10003001))
        self.assertEqual((self.submissions(), other["expired"]), (1, False))

    def test_a_build_of_another_version_is_never_withdrawn(self):
        other = self.apple.add(10002999, version="1.0.2", external="IN_BETA_REVIEW")
        older = self.apple.add(10003001, external="IN_BETA_REVIEW")
        self.apple.add(10003002)
        self.apple.add(10002998, version="1.0.2", external="WAITING_FOR_BETA_REVIEW")
        self.assertIn("Withdrawn: `build 10003001 of 1.0.3", self.post(10003002))
        self.assertEqual((older["expired"], other["expired"], self.apple.builds[-1]["expired"]), (True, False, False))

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
                self.assertIn(f"Apple says {state}", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))
        self.apple.builds = []
        self.apple.add(10003001, processing="INVALID")
        self.assertIn("finished processing as INVALID", self.asc("post", ok=False, APP_VERSION="1.0.3", BUILD_NUMBER="10003001"))

    def test_a_refused_build_does_not_answer_for_the_next_upload(self):
        refused = self.apple.add(10003001, processing="INVALID")
        named = {"APP_VERSION": "1.0.3", "BUILD_NUMBER": "10003001", "REFUSED_BUILD_ID": refused["id"]}
        self.assertEqual(self.asc("uploaded", **named), f"false{refused['id']}\n")
        self.assertIn("still missing", self.asc("post", ok=False, **named))
        self.apple.later = (3, {})
        self.assertIn("testers get it once Apple approves it", self.asc("post", **named, PROCESSING_TIMEOUT_MINUTES="1"))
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

    def test_preflight_changes_nothing(self):
        self.apple.add(10002001, version="1.0.2", external="IN_BETA_TESTING", groups={"ext"})
        self.apple.add(10002003, version="1.0.2", external="IN_BETA_REVIEW")
        out = self.asc("preflight")
        self.assertIn("In the group: `1.0.2 (10002001): IN_BETA_TESTING`", out)
        self.assertIn("In review: `1.0.2 (10002003): IN_BETA_REVIEW`", out)
        self.assertIn("Used, internal testers included: `10002001: 3 installs, 5 sessions`", out)
        self.assertIn("Public testers so far: `0 testers, 0 installed it; devices: none`", out)
        self.assertIn("Public testers in the last 90 days: `2 testers opened it, 7 sessions, 1 crashes`", out)
        self.assertNotIn("Name nobody may rely on", out)
        self.assertEqual(self.apple.writes, [])

    def test_one_unreadable_count_hides_no_other(self):
        for number in (10002001, 10002002):
            self.apple.add(number, version="1.0.2", external="IN_BETA_TESTING", groups={"ext"})
        self.apple.faults = {("GET", "/v1/builds/b10002002/metrics/betaBuildUsages"): [(403, False)],
                             ("GET", "/v1/betaGroups/ext/betaTesters"): [(400, False)]}
        out = self.asc("preflight")
        self.assertIn(": `10002002: not readable (403: X: Try later: busy); 10002001: 3 installs, 5 sessions`", out)
        self.assertIn("Public testers so far: `not readable (400: X: Try later: busy)`", out)
        self.assertIn("Public testers in the last 90 days: `2 testers opened it, 7 sessions, 1 crashes`", out)

    def test_public_installs_are_counted_by_build_without_names(self):
        def tester(state, *devices):
            return {"state": state, "email": "some@example.org", "firstName": "Some", "lastName": "Body",
                    "appDevices": [{"model": model, "platform": "IOS", "appBuildVersion": build} for model, build in devices]}

        self.apple.testers = [
            tester("INSTALLED", ("iPhone14_7", "10003005"), ("iPad16,3", "10003005")), tester("INSTALLED", ("iPhone17,1", "10003005")),
            tester("INSTALLED", ("iPhone 13", "1.0.3 (10003004)")), tester("INSTALLED", ("iPhone 13", None), (None, "10003004")),
            {"state": "INSTALLED", "appDevices": None}, tester("INSTALLED"), tester("ACCEPTED", ("iPhone 13", "10003005")), {"state": "INVITED"}]
        out = self.asc("preflight")
        self.assertIn("Public testers so far: `8 testers, 6 installed it; devices: unknown device with 10003004: 1, no device given: 2, "
                      "iPhone with an unknown build: 1, iPhone with 10003005: 2, iPhone with 1.0.3 (10003004): 1, iPad with 10003005: 1`", out)
        self.assertNotRegex(out, "Some|Body|@|iPhone ?1|iPad ?1|t1")

    def test_missing_and_partial_numbers_say_so(self):
        self.apple.links = {"next": "https://example.org/more"}
        out = self.asc("preflight")
        self.assertIn("so far: `of the first 0 testers, ", out)
        self.assertIn("90 days: `of the first 200: 2 testers opened it, ", out)
        for usages in ([], [{}], [{"dataPoints": []}]):
            with self.subTest(usages):
                self.apple.usages = usages
                self.assertIn("90 days: `Apple gave no numbers`", self.asc("preflight"))
        self.apple.usages = [{"dataPoints": [{"values": {"sessionCount": 0}}]}]
        self.assertIn("0 testers opened it, 0 sessions", self.asc("preflight"))

    def test_apples_reason_is_printed_without_addresses_and_denied_names(self):
        path = ("GET", "/v1/betaGroups/ext/betaTesters")
        self.apple.refusal = {"code": "X", "title": "No", "detail": "ask `a.b@example.org`\n::error::now " + "x" * 400}
        self.apple.faults = {path: [(400, False)]}
        out = self.asc("preflight")
        self.assertIn("so far: `not readable (400: X: No: ask (address withheld) ::error::now xxx", out)
        self.assertNotIn("x" * 300, out)
        for name in ("Some Body", "Some\nBody", "Some `Body"):
            with self.subTest(name):
                self.apple.refusal = {"code": "X", "title": "No", "detail": f"{name} may not"}
                self.apple.faults = {path: [(403, False)]}
                out = self.asc("preflight", SIGNING_NAME_DENYLIST="some body")
                self.assertIn("so far: `not readable (403: the reason contains a denylisted name)`", out)
                self.assertNotIn("Body", out)

    def test_counts_never_hold_up_or_stop_an_upload(self):
        self.apple.add(10002001, version="1.0.2", external="IN_BETA_TESTING", groups={"ext"})
        paths = ("/v1/builds/b10002001/metrics/betaBuildUsages", "/v1/betaGroups/ext/betaTesters", "/v1/betaGroups/ext/metrics/betaTesterUsages")
        self.apple.faults = {("GET", path): [(503, False)] * 5 for path in paths}
        self.assertEqual(self.asc("preflight").count("not readable (503: X: Try later: busy)"), 3)
        self.assertEqual([len(left) for left in self.apple.faults.values()], [4, 4, 4])
        # Names that are part of ordinary words.
        self.apple.faults = {}
        out = self.asc("preflight", SIGNING_NAME_DENYLIST="ester,session")
        self.assertEqual(out.count(": `contains a denylisted name (value withheld)`"), 3)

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


class Tag(unittest.TestCase):
    """ci/github/ios-testflight-tag.sh, with a stand-in for GitHub's API."""

    COMMIT, TAG_OBJECT = "c" * 40, "a" * 40

    def check(self, event="workflow_run", ok=True, broken=False, tags=None, main="behind", **env):
        tags = {"v1.0.3": ("commit", self.COMMIT)} if tags is None else tags
        with tempfile.TemporaryDirectory() as temp:
            temp = Path(temp)
            answers = {f"git/ref/tags/{name}": {"object": {"type": kind, "sha": sha}} for name, (kind, sha) in tags.items()}
            answers[f"git/tags/{self.TAG_OBJECT}"] = {"object": {"type": "tag", "sha": "b" * 40}}
            answers["git/tags/" + "b" * 40] = {"object": {"type": "commit", "sha": self.COMMIT}}
            answers[f"compare/refs/heads/main...{self.COMMIT}"] = {"status": main}
            for path, answer in answers.items():
                (temp / ("repos/o/r/" + path).replace("/", "_")).write_text(json.dumps(answer))
            (temp / "gh").write_text(f"""#!/bin/sh
echo "$2" >> {temp}/calls
{"echo 'gh: busy (HTTP 503)' >&2; exit 1" if broken else ""}
file={temp}/$(echo "$2" | tr / _)
[ -f "$file" ] || {{ echo '{{"message":"Not Found"}}'; echo 'gh: Not Found (HTTP 404)' >&2; exit 1; }}
jq -r "$4" "$file"
""")
            (temp / "gh").chmod(0o755)
            done = subprocess.run([str(ROOT / "ci/github/ios-testflight-tag.sh")], capture_output=True, text=True, env={
                "PATH": f"{temp}:{os.environ['PATH']}", "GITHUB_OUTPUT": str(temp / "out"), "GITHUB_REPOSITORY": "o/r",
                "GITHUB_REF": "refs/heads/main", "GITHUB_REF_TYPE": "branch", "GITHUB_REF_NAME": "main", "GITHUB_SHA": "d" * 40,
                "GITHUB_RUN_NUMBER": "7", "RETRY_SECONDS": "0", "EVENT": event, "RUN_EVENT": "push", "RUN_SHA": self.COMMIT,
                "TAG": "v1.0.3", "DRY_RUN": "", **env})
            self.assertEqual(done.returncode == 0, ok, done.stdout + done.stderr)
            written = (temp / "out").read_text().splitlines() if (temp / "out").exists() else []
            return dict(line.split("=", 1) for line in written)

    def test_a_release_tag_is_uploaded(self):
        self.assertEqual(self.check(), {"go": "true", "upload": "true", "tag": "v1.0.3", "sha": self.COMMIT, "version": "1.0.3",
                                        "short": "1.0.3", "code": "10003999"})
        out = self.check(TAG="v1.0.3-rc.12", tags={"v1.0.3-rc.12": ("commit", self.COMMIT)}, main="identical")
        self.assertEqual((out["version"], out["short"], out["code"]), ("1.0.3-rc.12", "1.0.3", "10003012"))

    def test_an_annotated_tag_is_followed_to_its_commit(self):
        self.assertEqual(self.check(tags={"v1.0.3": ("tag", self.TAG_OBJECT)})["sha"], self.COMMIT)

    def test_other_release_runs_end_quietly(self):
        for name, case in {
            "a pull request from a branch named like the tag": {"RUN_EVENT": "pull_request"},
            "the schedule": {"RUN_EVENT": "schedule", "TAG": "main"},
            "a branch named like a tag": {"tags": {}},
            "a tag that points elsewhere": {"tags": {"v1.0.3": ("commit", "e" * 40)}},
            "an annotated tag of another commit": {"tags": {"v1.0.3": ("tag", self.TAG_OBJECT)}, "RUN_SHA": self.TAG_OBJECT},
            "a commit ahead of main": {"main": "ahead"},
            "a commit beside main": {"main": "diverged"},
        }.items():
            with self.subTest(name):
                self.assertEqual(self.check(**case), {"go": "false"})

    def test_only_release_tags_count(self):
        for tag in ("v1.0", "v1.0.3-signcheck.1", "v0.0.0-rel1", "v0.1.0-dev.102+4f2f03d", "v1.0.3-rc.1x", "v1.0.3-rc.", "xv1.0.3",
                    "continuous", "v1.0.3/../../x", "v1.0.3;id", ""):
            with self.subTest(tag):
                self.assertEqual(self.check(TAG=tag, tags={tag.replace("/", "_"): ("commit", self.COMMIT)}), {"go": "false"})

    def test_no_answer_from_github_is_a_failure(self):
        self.assertEqual(self.check(ok=False, broken=True), {})

    def test_a_manual_run(self):
        manual = {"event": "workflow_dispatch", "RUN_EVENT": "", "RUN_SHA": ""}
        self.assertEqual(self.check(**manual, DRY_RUN="false")["upload"], "true")
        self.assertEqual(self.check(**manual, DRY_RUN="true")["upload"], "false")
        out = self.check(**manual, DRY_RUN="true", TAG="")
        self.assertEqual((out["go"], out["upload"], out["tag"], out["sha"]), ("true", "false", "", "d" * 40))
        self.assertRegex(out["version"], r"^\d+\.\d+\.\d+-dev\.7\.gddddddd$")
        for name, case in {
            "an upload of main": {"TAG": ""}, "from a branch": {"GITHUB_REF": "refs/heads/feat/x"},
            "from a tag": {"GITHUB_REF": "refs/tags/v1.0.3"}, "no such tag": {"tags": {}}, "outside main": {"main": "diverged"},
            "a rehearsal tag": {"TAG": "v0.0.0-rel1"},
        }.items():
            with self.subTest(name):
                self.assertEqual(self.check(**manual, ok=False, DRY_RUN="false", **case), {})


class Workflow(Case):
    def test_it_runs_from_main_and_only_the_build_uses_the_tag(self):
        doc, named = steps("ios-testflight.yml", "sign")
        self.assertEqual(doc["on"]["workflow_run"], {"workflows": ["Release"], "types": ["requested"]})
        self.assertEqual(set(doc["on"]), {"workflow_run", "workflow_dispatch"})
        refs = {name: [step.get("with", {}).get("ref", "") for step in job["steps"] if "actions/checkout@" in step.get("uses", "")]
                for name, job in doc["jobs"].items()}
        self.assertEqual({name: len(found) for name, found in refs.items()}, dict.fromkeys(refs, 1))
        self.assertEqual({name for name, found in refs.items() if "needs.check.outputs" in found[0]}, {"build"})
        self.assertTrue(refs["sign"][0].startswith("${{ github.sha }}"))
        self.assertNotIn("environment", doc["jobs"]["build"])
        self.assertIn('DashPay.xcarchive.tar" DashPay.xcarchive ', named["Sign the archive"]["run"])

    def test_only_a_tag_or_a_failed_check_is_reported(self):
        doc, _ = steps("ios-testflight.yml", "report")
        self.assertEqual(" ".join(doc["jobs"]["report"]["if"].split()), "${{ always() && github.event_name == 'workflow_run' "
                         "&& needs.again.outputs.again != 'true' && (needs.check.outputs.go == 'true' || (needs.check.result != 'success' "
                         "&& needs.check.result != 'skipped')) }}")

    def test_nothing_runs_on_a_timer(self):
        for workflow, job in (("ios-testflight.yml", "sign"), ("ios-testflight-testers.yml", "testers"), ("ios-testflight-again.yml", "again")):
            self.assertNotIn("schedule", steps(workflow, job)[0]["on"])

    def test_names_never_go_straight_into_a_script(self):
        for workflow, job in (("ios-testflight.yml", "report"), ("ios-testflight-testers.yml", "testers"), ("ios-testflight-again.yml", "again")):
            doc, _ = steps(workflow, job)
            for job in doc["jobs"].values():
                for step in job["steps"]:
                    self.assertNotIn("${{", step.get("run", ""))

    def test_a_dry_run_writes_nothing(self):
        doc, named = steps("ios-testflight.yml", "sign")
        self.assertEqual(doc["on"]["workflow_dispatch"]["inputs"]["dry_run"]["default"], "true")
        for name in ("Upload to TestFlight", "Internal and public testers"):
            self.assertEqual(named[name]["if"], "${{ needs.check.outputs.upload == 'true' }}")

    def test_only_reading_changes_nothing(self):
        doc, named = steps("ios-testflight-testers.yml", "testers")
        self.assertEqual(doc["on"]["workflow_dispatch"]["inputs"]["only_read"]["default"], "false")
        step = named["Internal and public testers"]
        self.assertEqual(step["env"]["MODE"], "${{ inputs.only_read && 'preflight' || 'post' }}")
        self.apple.add(10003001, external="IN_BETA_TESTING", groups={"ext"})
        for mode, ok, words in (("preflight", True, "10003001: 3 installs"), ("post", False, "APP_VERSION is not set")):
            with self.subTest(mode), tempfile.TemporaryDirectory() as temp:
                done = subprocess.run(["bash", "-c", step["run"]], cwd=ROOT, capture_output=True, text=True, timeout=60, env=self.env(
                    MODE=mode, APP_VERSION="", BUILD_NUMBER="", RUNNER_TEMP=temp, GITHUB_STEP_SUMMARY=f"{temp}/summary",
                    ASC_PRIVATE_KEY_BASE64=base64.b64encode(KEY.read_bytes()).decode()))
                self.assertEqual(done.returncode == 0, ok, done.stdout + done.stderr)
                self.assertIn(words, done.stdout)
                self.assertEqual((self.apple.writes, os.listdir(temp)), ([], ["summary"]))

    def test_a_second_release_run_of_a_tag_uploads_nothing(self):
        doc, _ = steps("ios-testflight.yml", "sign")
        group = doc["jobs"]["sign"]["concurrency"]
        self.assertIn("needs.check.outputs.tag", group["group"])
        self.assertEqual(group["cancel-in-progress"], "false")
        self.assertTrue(self.upload("exit 0")[0])
        self.apple.add(10003001)
        self.post(10003001, WHAT_TO_TEST="Text")
        state = dict(self.apple.builds[0])
        self.assertFalse(self.upload("exit 1")[0])
        self.post(10003001, WHAT_TO_TEST="Text")
        self.assertEqual((len(self.apple.builds), self.apple.builds[0], self.submissions()), (1, state, 1))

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
        # Not there before the upload and right after it, but a moment later.
        self.apple.later = (3, {"processing": "PROCESSING"})
        self.assertTrue(self.upload("exit 1", wait=1)[0])

    def test_no_upload_while_apple_does_not_answer(self):
        self.apple.faults = {("GET", "/v1/builds"): [(503, False)] * 5}
        called, out = self.upload("exit 0", ok=False)
        self.assertFalse(called)
        self.assertIn("-> 503", out)


class Again(unittest.TestCase):
    """ci/github/ios-testflight-again.sh, with a stand-in for GitHub."""

    DROPPED = "The job was not acquired by Runner of type hosted even after multiple attempts"

    def job(self, ident, conclusion="success", runner=5, steps=9, status="completed", name="A job"):
        return {"id": ident, "name": name, "status": status, "conclusion": conclusion, "runner_id": runner, "steps": [{}] * steps}

    def dropped_job(self, ident=2):
        return self.job(ident, "cancelled", 0, 0)

    def run_script(self, *args, jobs=None, notes=None, ok=True, runs=(".github/workflows/ios-testflight.yml 1 completed",),
                   broken="", attempt="1", now="1", repeat_as=""):
        jobs = [self.job(1), self.dropped_job(), self.job(3, None, status="in_progress", steps=1)] if jobs is None else jobs
        notes = {2: [self.DROPPED, "capacity constraints"], **(notes or {})}
        with tempfile.TemporaryDirectory() as temp:
            temp = Path(temp)
            (temp / "jobs").write_text(json.dumps({"jobs": jobs}))
            (temp / "runs").write_text("\n".join(runs) + "\n")
            for ident, messages in notes.items():
                (temp / f"notes{ident}").write_text(json.dumps([{"message": m} for m in messages]))
            (temp / "gh").write_text(f"""#!/bin/sh
case "$*" in
  *"${{BROKEN:-nothing}}"*) echo '{{"message":"busy"}}'; exit 1 ;;
  *rerun-failed-jobs*) head -1 {temp}/runs | grep -q completed || exit 1; echo "rerun $*" >> {temp}/log ;;
  "workflow run"*) echo "$*" >> {temp}/log ;;
  */attempts/*/jobs*) cat {temp}/jobs ;;
  */annotations*) id=${{2#*check-runs/}}; cat {temp}/notes${{id%/annotations}} ;;
  *actions/runs/77*run_attempt) echo "${{NOW:-1}}" ;;
  *actions/runs/77*) head -1 {temp}/runs; [ $(wc -l < {temp}/runs) -gt 1 ] && sed -i.bak 1d {temp}/runs; exit 0 ;;
esac
""")
            (temp / "gh").chmod(0o755)
            env = {"PATH": f"{temp}:{os.environ['PATH']}", "GITHUB_REPOSITORY": "o/r", "GITHUB_RUN_ID": "77", "SUBJECT": "v1.0.3",
                   "GITHUB_RUN_ATTEMPT": attempt, "GITHUB_OUTPUT": str(temp / "out"), "GITHUB_STEP_SUMMARY": str(temp / "summary"),
                   "GITHUB_EVENT_NAME": "workflow_run", "REPEAT_AS": repeat_as, "NOW": now, "RETRY_SECONDS": "0", "POLL_SECONDS": "0"}
            if broken:
                env["BROKEN"] = broken
            done = subprocess.run([str(ROOT / "ci/github/ios-testflight-again.sh"), *args], env=env, capture_output=True, text=True, timeout=60)
            self.assertEqual(done.returncode == 0, ok, done.stdout + done.stderr)
            read = lambda name: (temp / name).read_text().splitlines() if (temp / name).exists() else []
            return read("out"), read("log")

    def test_a_dropped_job_starts_the_repeat(self):
        out, log = self.run_script("check")
        self.assertEqual(out, ["dropped=true", "again=true"])
        self.assertEqual(log, ["workflow run ios-testflight-again.yml -R o/r --ref main -f run=77 -f attempt=1 -f subject=v1.0.3 "
                         "-f event=workflow_run"])

    def test_the_tries_are_limited(self):
        self.assertEqual(self.run_script("check", attempt="4")[0], ["dropped=true", "again=true"])
        self.assertEqual(self.run_script("check", attempt="5"), (["dropped=true", "again=false"], []))
        self.assertEqual(self.run_script("rerun", "77", "5", ok=False, runs=[".github/workflows/ios-testflight.yml 5 completed"])[1], [])

    FAILED = {"id": 2, "name": "A job", "status": "completed", "conclusion": "failure", "runner_id": 5, "steps": [{}]}
    OTHER_ENDS = {
        "a failure inside the job": {"jobs": [FAILED]},
        "a failure beside a dropped job": {"jobs": [FAILED, {**FAILED, "id": 3, "conclusion": "cancelled", "runner_id": 0, "steps": []}],
                                           "notes": {3: [DROPPED]}},
        "a job that ran out of time": {"jobs": [{**FAILED, "conclusion": "cancelled"}]},
        "a machine that got lost after a step": {"jobs": [{**FAILED, "conclusion": "cancelled", "runner_id": 0}]},
        "a waiting job that a person cancelled": {"jobs": [{**FAILED, "conclusion": "cancelled", "runner_id": 0, "steps": []}],
                                                  "notes": {2: ["The run was canceled by @someone."]}},
        "a machine without a step yet": {"jobs": [{**FAILED, "conclusion": "cancelled", "steps": []}]},
        "a failure without a machine": {"jobs": [{**FAILED, "runner_id": 0, "steps": []}]},
        "no unsuccessful job": {"jobs": [{**FAILED, "conclusion": "success"}]},
    }

    def test_nothing_else_is_repeated(self):
        for name, case in self.OTHER_ENDS.items():
            with self.subTest(name):
                self.assertEqual(self.run_script("check", **case), (["dropped=false", "again=false"], []))
                self.assertEqual(self.run_script("rerun", "77", "1", ok=False, **case)[1], [])

    def test_the_repeat_waits_for_the_end(self):
        path = ".github/workflows/ios-testflight.yml"
        done = [self.job(1), self.dropped_job(), self.job(3), self.job(4, "skipped", 0, 0)]
        log = self.run_script("rerun", "77", "1", jobs=done, runs=[f"{path} 1 in_progress", f"{path} 1 queued", f"{path} 1 completed"])[1]
        self.assertEqual(log, ["rerun api -X POST repos/o/r/actions/runs/77/rerun-failed-jobs --silent"])

    def test_a_run_that_somebody_repeated_already_is_left_alone(self):
        self.assertEqual(self.run_script("rerun", "77", "1", runs=[".github/workflows/ios-testflight.yml 2 queued"])[1], [])
        jobs = [self.dropped_job()]
        self.assertEqual(self.run_script("rerun", "77", "1", jobs=jobs, broken="rerun-failed-jobs", now="2")[1], [])
        self.run_script("rerun", "77", "1", jobs=jobs, broken="rerun-failed-jobs", ok=False)

    def test_a_start_on_macos_is_repeated_under_its_own_name(self):
        self.assertIn("-f event=macos-start", self.run_script("check", repeat_as="macos-start")[1][0])
        self.assertEqual(self.run_script("rerun", "77", "1", jobs=[self.dropped_job()], runs=[".github/workflows/macos-start.yml 1 completed"])[1],
                         ["rerun api -X POST repos/o/r/actions/runs/77/rerun-failed-jobs --silent"])

    def test_only_these_workflows_can_be_repeated(self):
        for path in ("ci.yml", "release-sign.yml", "ios-testflight-testers.yml", "releaseXyml"):
            with self.subTest(path):
                self.assertEqual(self.run_script("rerun", "77", "1", ok=False, runs=[f".github/workflows/{path} 1 completed"])[1], [])
        self.assertEqual(self.run_script("rerun", "77/x", "1", ok=False)[1], [])

    PUBLISH = "Publish (releases, continuous, attestations)"

    def test_a_release_run_is_repeated_until_it_has_published(self):
        release = {"runs": [".github/workflows/release.yml 1 completed"]}
        rerun = ["rerun api -X POST repos/o/r/actions/runs/77/rerun-failed-jobs --silent"]
        waiting = [self.job(1), self.dropped_job(), self.job(3, "skipped", 0, 0, name=self.PUBLISH)]
        self.assertEqual(self.run_script("rerun", "77", "1", jobs=waiting, **release)[1], rerun)
        dropped_itself = [self.job(1), {**self.dropped_job(), "name": self.PUBLISH}]
        self.assertEqual(self.run_script("rerun", "77", "1", jobs=dropped_itself, **release)[1], rerun)
        published = [self.job(1), self.dropped_job(), self.job(3, name=self.PUBLISH)]
        self.assertEqual(self.run_script("rerun", "77", "1", jobs=published, ok=False, **release)[1], [])
        self.assertEqual(self.run_script("check", jobs=published), (["dropped=false", "again=false"], []))

    def test_release_uses_it(self):
        doc, _ = steps("release.yml", "again")
        again, publish = doc["jobs"]["again"], doc["jobs"]["publish"]
        self.assertEqual(set(again["needs"]), set(doc["jobs"]) - {"again"})
        self.assertEqual(again["if"], "${{ always() && github.event_name == 'push' && startsWith(github.ref, 'refs/tags/v') "
                         "&& needs.publish.result != 'success' }}")
        self.assertEqual(publish["name"], self.PUBLISH)
        self.assertEqual([step.get("with", {}).get("ref") for step in again["steps"] if "uses" in step], ["main"])
        self.assertEqual(again["steps"][-1]["run"], "ci/github/ios-testflight-again.sh check")
        self.assertEqual(again["steps"][-1]["env"]["SUBJECT"], "${{ github.ref_name }}")
        self.assertNotIn("outputs", again)

    def test_no_answer_from_github_is_a_failure(self):
        for broken in ("attempts/1/jobs", "annotations"):
            with self.subTest(broken):
                self.assertEqual(self.run_script("check", ok=False, broken=broken), ([], []))

    def test_a_repeat_that_cannot_start_still_reports_the_drop(self):
        self.assertEqual(self.run_script("check", broken="workflow run"), (["dropped=true", "again=false"], []))
        doc, named = steps("ios-testflight-again.yml", "report")
        self.assertIn("ios-testflight-issue.sh dropped", named["Open the issue"]["run"])
        self.assertIn("actions/runs/${{ inputs.run }}", named["Open the issue"]["env"]["RUN"])

    def test_the_workflows_use_it(self):
        doc, _ = steps("ios-testflight.yml", "again")
        again, report = doc["jobs"]["again"], doc["jobs"]["report"]
        # GitHub calls a dropped job "abandoned" here, so the conditions ask for anything but a success.
        self.assertEqual(" ".join(again["if"].split()), "${{ always() && github.ref == 'refs/heads/main' && "
                         "needs.sign.result != 'success' && (needs.check.outputs.go "
                         "== 'true' || (needs.check.result != 'success' && needs.check.result != 'skipped')) }}")
        self.assertEqual(set(again["needs"]), {"check", "build", "sign"})
        self.assertIn("again", report["needs"])
        self.assertIn("needs.again.outputs.again != 'true'", report["if"])
        self.assertIn("needs.again.outputs.dropped == 'true' && 'dropped' || needs.sign.result", json.dumps(report["steps"]))
        self.assertEqual(doc["jobs"]["sign"]["runs-on"], "${{ inputs.mac == 'arm64' && 'macos-26' || 'macos-26-intel' }}")
        self.assertEqual(doc["on"]["workflow_dispatch"]["inputs"]["mac"]["default"], "intel")
        other, _ = steps("ios-testflight-again.yml", "again")
        self.assertEqual(list(other["on"]), ["workflow_dispatch"])
        self.assertNotIn("secrets.", json.dumps(other))
        self.assertNotIn("environment", other["jobs"]["again"])
        self.assertEqual(other["jobs"]["report"]["if"], "${{ always() && github.ref == 'refs/heads/main' && (inputs.event == "
                         "'workflow_run' || inputs.event == 'macos-start') && needs.again.result != 'success' }}")


class Issue(unittest.TestCase):
    def run_script(self, result, open_titles, *more):
        with tempfile.TemporaryDirectory() as temp:
            gh = Path(temp) / "gh"
            listed = json.dumps([{"number": 7, "title": t} for t in open_titles])
            gh.write_text(f"#!/bin/sh\necho \"$1 $2\" >> {temp}/log; echo \"$*\" >> {temp}/all\n[ \"$2\" = list ] && echo '{listed}'\nexit 0\n")
            gh.chmod(0o755)
            subprocess.run([str(ROOT / "ci/github/ios-testflight-issue.sh"), result, "S", "The build", "https://x", *more], check=True,
                           capture_output=True, env={"PATH": f"{temp}:{os.environ['PATH']}", "GH_REPO": "o/r"})
            self.said = (Path(temp) / "all").read_text()
            return [line for line in (Path(temp) / "log").read_text().split("\n") if line and line != "issue list"]

    def test_one_issue_while_it_fails(self):
        self.assertEqual(self.run_script("failure", []), ["issue create"])
        self.assertEqual(self.run_script("skipped", ["Nightly failure: other"]), ["issue create"])
        self.assertEqual(self.run_script("dropped", []), ["issue create"])
        self.assertIn("The build did not reach the TestFlight testers. GitHub had no free machine", self.said)
        self.assertEqual(self.run_script("failure", [], "did not start"), ["issue create"])
        self.assertIn("The build did not start. The run's summary", self.said)
        self.assertEqual(self.run_script("failure", ["Nightly failure: S"], "did not start"), ["issue comment"])
        self.assertEqual(self.run_script("failure", ["Nightly failure: S"], ""), [])
        self.assertEqual(self.run_script("failure", [], ""), ["issue create"])
        self.assertIn("did not reach the TestFlight testers", self.said)
        self.assertEqual(self.run_script("failure", ["Nightly failure: S"]), [])
        self.assertEqual(self.run_script("success", ["Nightly failure: S"]), ["issue close"])
        self.assertEqual(self.run_script("success", []), [])


if __name__ == "__main__":
    unittest.main()
