#!/usr/bin/env python3
"""A stand-in for `gh` with GitHub's releases and runs behind it, for promotion-test.sh and ship-test.sh. State:
$FAKE/state.json.

It follows GitHub's rules where they matter here: a draft or a pre-release is never Latest, published releases are
immutable, Latest falls back to the newest full release (by our IDs; GitHub goes by the commit's date), and a release
published without make_latest=false becomes Latest. A write with a conditional header is refused. STALE=N: the N reads of releases after a write answer from before it.
After every write it appends the state of Latest to $FAKE/history.

Lists of runs start with the newest, and times are whole seconds: all runs that are dispatched here start in the same one.
Issues and comments are in `texts` by their number, and what a login may do is in `people`.
A dispatched run gets the title that the workflow's own `run-name` gives it, from the files in $WORKFLOWS.

`gh run download` copies $FAKE/artifacts/<run>/<name>, and `gh release download` the release's assets.
`gh attestation verify` accepts the files whose SHA-256 is in $FAKE/attested. With $FAKE/attested-by, a line there "SHA-256 workflow ref
commit" must match what the call asks for. MEANWHILE=N runs $FAKE/meanwhile, another
person's work, right before write N, and MEANWHILE_CALL=N right before call N of `gh` since $FAKE/calls was removed.

FAIL_READ=TEXT fails the calls with TEXT in their path or options, all of them or the first FAIL_TIMES since $FAKE/failed was removed,
and with MEANWHILE_CALL only from call FAIL_FROM on.
FAIL_START=WORKFLOW refuses to start that one.
FAIL_AT=N with FAIL=before|after|kill breaks write N: refused, done but answered with an error, or done and the caller
killed.
"""
import datetime
import fnmatch
import hashlib
import json
import os
import pathlib
import re
import shutil
import signal
import subprocess
import sys

root = pathlib.Path(os.environ["FAKE"])
state_file = root / "state.json"
db = json.loads(state_file.read_text())


def stale():
    """The state from before the last write, while GitHub would still answer so."""
    left = root / "stale-reads"
    n = int(left.read_text()) if os.environ.get("STALE") and left.exists() else 0
    if n <= 0:
        return None
    left.write_text(str(n - 1))
    return json.loads((root / "before.json").read_text())


def fail(text):
    print(f"gh: {text}", file=sys.stderr)
    if sys.argv[1:2] == ["api"] and "(HTTP " in text and "--silent" not in sys.argv:
        # As the real one: the body of the error goes to stdout, and --jq does not apply. It may end in a line break.
        sys.stdout.write(json.dumps({"message": text}) + ("\n" if os.environ.get("FAIL_BODY") == "line" else ""))
    sys.exit(1)


def full(r):
    return not r["draft"] and not r["prerelease"]


def latest():
    chosen = [r for r in db["releases"] if full(r) and r["id"] == db.get("latest")]
    return (chosen or sorted((r for r in db["releases"] if full(r)), key=lambda r: r["id"], reverse=True) or [None])[0]


def write(change):
    db["writes"] = db.get("writes", 0) + 1
    if str(db["writes"]) == os.environ.get("MEANWHILE") and (root / "meanwhile").exists():
        (root / "meanwhile").rename(root / "meanwhile-done")
        subprocess.run(["bash", str(root / "meanwhile-done")], check=True)
        sys.exit(subprocess.run([sys.executable, *sys.argv], check=False).returncode)
    hit = str(db["writes"]) == os.environ.get("FAIL_AT")
    mode = os.environ.get("FAIL")
    if hit and mode == "before":
        state_file.write_text(json.dumps(db))
        fail("boom (HTTP 500)")
    if os.environ.get("STALE"):
        shutil.copy(state_file, root / "before.json")
        (root / "stale-reads").write_text(os.environ["STALE"])
    if os.environ.get("MEANWHILE_CALL"):
        shutil.copy(root / "calls", root / "write-call")
    result = change()
    state_file.write_text(json.dumps(db))
    now = latest()
    with open(root / "history", "a", encoding="utf-8") as f:
        f.write((now["tag_name"] if now else "none") + "\n")
    if hit and mode == "kill":
        os.kill(os.getppid(), signal.SIGKILL)
        sys.exit(1)
    if hit:
        fail("Bad Gateway (HTTP 502)")
    return result


def by(key, value):
    for r in db["releases"]:
        if str(r[key]) == value:
            return r
    fail("Not Found (HTTP 404)")


def change_release(r, fields):
    was_public = not r["draft"]
    if str(fields.get("make_latest", "")).lower() == "true" and (fields.get("prerelease", r["prerelease"]) or fields.get("draft", r["draft"])):
        fail("Drafts and prereleases cannot be set as latest (HTTP 422)")
    make_latest = str(fields.pop("make_latest", "true" if not was_public else "keep")).lower()
    r.update(fields)
    if make_latest == "true":
        if full(r):
            db["latest"] = r["id"]
    if was_public and r["draft"]:
        fail("Validation Failed (HTTP 422)")
    return r


def title(workflow, inputs, ref):
    """The workflow's run-name, evaluated as GitHub does it: && and || give one of their sides, a missing input is empty."""
    text = (pathlib.Path(os.environ["WORKFLOWS"]) / workflow).read_text(encoding="utf-8")
    found = re.search(r"^run-name: (.*)$", text, re.M)
    if not found:
        return re.search(r"^name: (.*)$", text, re.M).group(1)

    class Inputs:
        def __getattr__(self, name):
            return inputs.get(name, "")

    def value(match):
        code = match.group(1).replace("&&", " and ").replace("||", " or ")
        return str(eval(code, {"inputs": Inputs(), "format": lambda s, *a: s.format(*a)}))  # noqa: S307 - our own files
    return re.sub(r"\$\{\{ (.*?) \}\}", value, found.group(1))


def dispatch(args):
    workflow, inputs, ref = args[2], {}, ""
    for option, value in zip(args, args[1:]):
        if option == "--ref":
            ref = value
        if option == "-f":
            key, text = value.split("=", 1)
            inputs[key] = text
    known = (pathlib.Path(os.environ["WORKFLOWS"]) / workflow).read_text(encoding="utf-8")
    for key in inputs:
        if not re.search(rf"(?m)^      {key}:$", known):
            fail(f"Unexpected inputs provided: {key} (HTTP 422)")
    db["next"] += 1
    db["runs"].setdefault(workflow, []).append({
        "id": db["next"], "event": "workflow_dispatch", "status": "queued", "conclusion": None, "run_attempt": 1, "head_branch": ref,
        "display_title": title(workflow, inputs, ref), "inputs": inputs, "head_sha": db["heads"][ref],
        "created_at": "2026-01-05T00:00:00Z"})
    state_file.write_text(json.dumps(db))


def listed(runs, query):
    for part in query.split("&"):
        key, _, value = part.partition("=")
        field = {"branch": "head_branch", "event": "event", "head_sha": "head_sha"}.get(key)
        if field:
            runs = [r for r in runs if r.get(field) == value]
    return sorted(runs, key=lambda r: (r["created_at"], r["id"]), reverse=True)


def main():
    args = sys.argv[1:]
    if os.environ.get("MEANWHILE_CALL"):
        calls = root / "calls"
        n = int(calls.read_text()) + 1 if calls.exists() else 1
        calls.write_text(str(n))
        if str(n) == os.environ["MEANWHILE_CALL"] and (root / "meanwhile").exists():
            (root / "meanwhile").rename(root / "meanwhile-done")
            subprocess.run(["bash", str(root / "meanwhile-done")], check=True)
            os.environ.pop("MEANWHILE_CALL")
            sys.exit(subprocess.run([sys.executable, *sys.argv], check=False).returncode)
    if not os.environ.get("GH_TOKEN"):
        fail("To use GitHub CLI in a GitHub Actions workflow, set the GH_TOKEN environment variable")
    if os.environ.get("FAIL_READ") and args[0] == "api" and os.environ["FAIL_READ"] in " ".join(args[1:]):
        failed = root / "failed"
        n = len(failed.read_text()) if failed.exists() else 0
        early = os.environ.get("MEANWHILE_CALL") and int((root / "calls").read_text()) < int(os.environ.get("FAIL_FROM", "0"))
        if n < int(os.environ.get("FAIL_TIMES", "1000")) and not early:
            failed.write_text("x" * (n + 1))
            fail("Bad Gateway (HTTP 502)")
    if args[:2] == ["workflow", "run"] and args[2] == os.environ.get("FAIL_START"):
        fail("could not create workflow dispatch event (HTTP 500)")
    if args[:2] == ["workflow", "run"]:
        dispatch(args)
        return
    if args[:2] == ["attestation", "verify"]:
        have = hashlib.sha256(pathlib.Path(args[2]).read_bytes()).hexdigest()
        given = dict(zip(args[3:], args[4:]))
        by_whom = " ".join([have, given["--signer-workflow"].rpartition("/")[2], given["--source-ref"], given["--source-digest"]])
        exact = root / "attested-by"
        if have not in (root / "attested").read_text().split() and not (exact.exists() and by_whom in exact.read_text().splitlines()):
            fail("no attestations found (HTTP 404)")
        return
    if args[:2] == ["run", "download"]:
        given = dict(zip(args[3:], args[4:]))
        kept = root / "artifacts" / args[2] / given["-n"]
        if not kept.is_dir():
            fail("no valid artifacts found to download")
        shutil.copytree(kept, given["-D"], symlinks=True)
        return
    if args[:2] == ["release", "download"]:
        release, names = by("tag_name", args[2]), [v for o, v in zip(args, args[1:]) if o == "-p"]
        for a in release["assets"]:
            if any(fnmatch.fnmatchcase(a["name"], n) for n in names):
                shutil.copy(root / f"asset-{a['id']}", pathlib.Path(dict(zip(args, args[1:])).get("-D", ".")) / a["name"])
        return
    if args[:2] == ["release", "view"]:
        print(json.dumps({"isPrerelease": by("tag_name", args[2])["prerelease"]}))
        return
    if args[:2] == ["release", "upload"]:
        r, path = by("tag_name", args[2]), pathlib.Path(args[3])
        if not r["draft"]:
            fail("Cannot upload assets to an immutable release. (HTTP 422)")
        if any(a["name"] == path.name for a in r["assets"]):
            fail("already_exists (HTTP 422)")

        def upload():
            db["next"] += 1
            data = path.read_bytes()
            if os.environ.get("FAKE_CORRUPT") == path.name:
                data += b"x"
            (root / f"asset-{db['next']}").write_bytes(data)
            r["assets"].append({"id": db["next"], "name": path.name, "state": "uploaded",
                                "digest": "sha256:" + hashlib.sha256(data).hexdigest()})
        write(upload)
        return
    if args[0] != "api":
        fail(f"unexpected call: {args}")
    method, path, jq, fields, silent, conditional, i = "GET", None, None, {}, False, False, 1
    while i < len(args):
        a = args[i]
        if a in ("-X", "--jq", "--input", "-f", "-F", "-H"):
            v = args[i + 1]
            if a == "-X":
                method = v
            elif a == "--jq":
                jq = v
            elif a == "--input":
                fields = json.loads(pathlib.Path(v).read_text())
            elif a == "-H":
                conditional = conditional or v.lower().startswith("if-")
            else:
                k, v = v.split("=", 1)
                fields[k] = json.loads(v) if a == "-F" else v
            i += 2
            continue
        if a == "--silent":
            silent = True
        elif a != "--paginate":
            path = a.removeprefix("repos/o/r/")
        i += 1
    if conditional and method != "GET":
        fail("Conditional request headers are not allowed in unsafe requests unless supported by the endpoint (HTTP 400)")
    parts = path.split("?")[0].split("/")
    out = None
    if method == "GET" and parts[0] == "releases" and parts[1:2] != ["assets"]:
        old = stale()
        if old:
            db.clear()
            db.update(old)
    if parts[0] == "releases":
        if method == "POST":
            def create():
                db["next"] += 1
                r = {"id": db["next"], "assets": [], "author": {"login": "github-actions[bot]"}, "published_at": None,
                     "draft": True, "prerelease": False, "body": ""}
                db["releases"].insert(0, r)
                return change_release(r, dict(fields, draft=fields.get("draft", False)))
            out = write(create)
        elif parts[1:2] == ["assets"]:
            if method == "GET":
                sys.stdout.buffer.write((root / f"asset-{parts[2]}").read_bytes())
                return
            r = next(r for r in db["releases"] if any(str(a["id"]) == parts[2] for a in r["assets"]))
            if not r["draft"]:
                fail("immutable release (HTTP 422)")
            write(lambda: r["assets"].__setitem__(slice(None), [a for a in r["assets"] if str(a["id"]) != parts[2]]))
        elif len(parts) == 1:
            out = db["releases"]
        elif parts[1] == "latest":
            out = latest() or fail("Not Found (HTTP 404)")
        elif parts[1] == "tags":
            out = by("tag_name", parts[2])
            if out["draft"]:
                fail("Not Found (HTTP 404)")
        else:
            out = by("id", parts[1])
            if method == "PATCH":
                def patch():
                    publishes = out["draft"] and fields.get("draft") is False
                    r = change_release(out, fields)
                    if publishes:
                        r["immutable"] = True
                        r["published_at"] = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
                    return r
                out = write(patch)
            elif len(parts) == 3:
                out = out["assets"]
    elif parts[0] == "collaborators":
        out = {"permission": db.get("people", {}).get(parts[1]) or fail("Not Found (HTTP 404)")}
    elif parts[0] == "issues" and len(parts) > 1:
        out = db.get("texts", {}).get(parts[-1]) or fail("Not Found (HTTP 404)")
    elif parts[0] == "issues":
        out = db["issues"].get(path.split("labels=")[1].split("&")[0], [])
    elif parts[:2] == ["actions", "workflows"]:
        if parts[2] not in db["runs"]:
            fail("Not Found (HTTP 404)")
        out = {"workflow_runs": listed(db["runs"][parts[2]], path.partition("?")[2]) if "heads" in db else db["runs"][parts[2]]}
    elif parts[:2] == ["actions", "runs"] and parts[-1] == "rerun-failed-jobs":
        for runs in db["runs"].values():
            for r in runs:
                if str(r["id"]) == parts[2]:
                    r.update(status="queued", conclusion=None, run_attempt=r["run_attempt"] + 1)
        state_file.write_text(json.dumps(db))
    elif parts[:2] == ["actions", "runs"] and len(parts) == 3:
        out = next((dict(r, path=f".github/workflows/{w}", head_repository={"full_name": r.get("from", "o/r")})
                    for w, runs in db["runs"].items() for r in runs if str(r["id"]) == parts[2]), None) or fail("Not Found (HTTP 404)")
    elif parts[0] == "commits":
        out = {"sha": subprocess.run(["git", "rev-parse", f"refs/tags/{parts[1]}^{{commit}}"], capture_output=True, text=True, check=True).stdout.strip()}
    elif parts[0] == "compare":
        base, head = parts[1].split("...")
        out = {"status": "identical" if subprocess.run(["git", "merge-base", "--is-ancestor", head, base], check=False).returncode == 0 else "diverged"}
    elif parts[:2] == ["actions", "runs"]:
        run = next((r for runs in db["runs"].values() for r in runs if str(r["id"]) == parts[2]), {})
        out = {"jobs": [{"name": n, "conclusion": "success"} for n in run.get(
            "jobs", ("Rust tests (Linux)", "UI tests (Playwright, axe)", "Tauri E2E (tauri-driver, Linux)", "Regtest suites (T1)"))]}
    elif parts[:2] == ["git", "tags"]:
        out = {"verification": {"verified": bool(db.get("verified"))}}
    elif parts[0] == "git":
        what = db.get("signatures", {}).get(parts[-1]) or fail("Not Found (HTTP 404)")
        out = {"object": {"sha": what["sha"]}} if parts[1] == "ref" else {"tree": [{"path": p} for p in what["files"]]}
    else:
        fail(f"unexpected path {path}")
    if out is None or silent:
        return
    text = json.dumps(out)
    if jq:
        text = subprocess.run(["jq", "-r", jq], input=text, capture_output=True, text=True, check=True).stdout
    sys.stdout.write(text)


main()
