#!/usr/bin/env python3
"""Supply-chain rules for the workflows (#1929), checked on every pull request (ci.yml, `changes`).

  python3 -I ci/github/workflow-lint.py [--root DIR]

1. Every `uses:` in .github/ (steps of workflows and composite actions, and job-level reusable
   workflows) names a local action or workflow (`./…`), or a third-party one at a full 40-hex commit
   SHA. A `docker://` image needs an `@sha256:` digest.
2. The release workflows (the TestFlight ones too), and every local action or reusable workflow they reach, restore no Actions
   cache: no Swatinem/rust-cache, no setup-node `cache:` input, no sccache GitHub Actions cache, no
   actions/cache. Runs on main write the caches a tag's run reads, and restoring one extracts a tar
   archive that can write any path on the runner, so an entry would be built into a release that is
   then signed. A local composite action may keep actions/cache steps for other workflows only behind
   `if: inputs.cache == 'true'`, and a release workflow must call it with `cache: 'false'`.
3. Container and service images in the release workflows are pinned by @sha256 digest.
4. Signing and publishing may use the runner's installed tools and the pinned osslsigncode build.
   Their workflows cannot install osslsigncode or GnuPG with Homebrew.
5. In release.yml, a build holds no key and a job that holds a key builds nothing: `secrets.` appears only in a step
   `env:` of a job in an environment (`release-signing`: macos-sign, dashpay-desktop-rc-feed, android-sign), and no job
   hands secrets to a reusable workflow (`secrets:`, `inherit` included); such a job
   uses no action but checkout and the artifact actions, and runs no build or package tool (cargo, rustup, pnpm, npm,
   node, gradle, tauri, xcodebuild, make, pip, apt-get, brew, …); and only the `publish` job may grant a write
   permission. The two exceptions may grant `actions: write` and no other write: `preempt`, to cancel scheduled builds a
   release tag's run would wait behind, and `again`, to repeat a run when GitHub dropped one of its jobs. They are in no
   environment and, like a job in one, use no action but checkout and the artifact actions and run no build or package tool.
   `again` checks out `main`, so that only main's script gets the permission.
6. `runs-on` is one of these forms, and anything else fails (docs/ci.md, "Runners"):
   - a GitHub-hosted label, named literally, or a choice between two of them, both literal, by an input or by another job's output. These are the only forms for a job of a release workflow, or one that is in an
     environment, names a secret or may write contents, packages, id-token or attestations: the build provenance users
     verify says so, and no key may reach our machines;
   - a literal `fromJSON('{…}')[matrix.x]` map of hosted labels;
   - `vars.X || 'ubuntu-24.04'`, the way to our self-hosted light pool. A workflow that runs on pull_request or
     workflow_call must also send a fork's pull request to the hosted runner;
   - BUILD_RUNNER, ci.yml's short jobs on the self-hosted build pool, while the job it names in the same workflow sets
     that output with exactly BUILD_RUNNER_OUTPUT, which keeps forks and bots on the hosted runner, and the workflow
     runs on no event but BUILD_RUNNER_EVENTS.
   A job that runs in a cancelled run too (always(), cancelled(), !success(), !failure()) may not name a hosted label,
   unless it is one that must: while it waits for a hosted runner, the run that replaced it cannot start.
   A reusable workflow is a local one, so that its runners are checked too, and only a release workflow hands one a
   release write permission.
7. The three workflows that run the released app (macos-qa.yml, linux-smoke.yml, rc-smoke.yml) run a downloaded program, partly
   before anybody approved it. They name no secret and no environment, call no reusable workflow, and state permissions that are
   all read-only. No `env` of the workflow or a job has the run's token. The stand-in for github.com (ci/update-test/) puts a
   certificate it made itself on the runner, so no other workflow or action may name it. A script that they call is not read.

The files are parsed as YAML (PyYAML, part of the hosted Ubuntu runner's Python), so flow style, quoting
and anchors read as GitHub reads them. Exits 1 and prints every break.
"""

import argparse
import json
import pathlib
import re
import sys

try:
    import yaml
except ImportError:  # pragma: no cover
    sys.exit("::error::workflow-lint: needs PyYAML (python3-yaml)")

PINNED = re.compile(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+(?:/[^@\s]+)?@[0-9a-f]{40}$")
DOCKER = re.compile(r"^docker://[^@\s]+@sha256:[0-9a-f]{64}$")
TESTFLIGHT_WORKFLOWS = ("ios-testflight.yml", "ios-testflight-again.yml", "ios-testflight-testers.yml")
RELEASE_WORKFLOWS = ("release.yml", "release-sign.yml", "release-sign-stable.yml", "release-publish-signed.yml",
                     *TESTFLIGHT_WORKFLOWS)
CACHE_ACTIONS = ("actions/cache", "actions/cache/restore", "actions/cache/save")
GUARD = re.compile(r"^inputs\.cache\s*==\s*'true'$")
COMPILER_CACHE = re.compile(r"RUSTC_WORKSPACE_WRAPPER|RUSTC_WRAPPER|SCCACHE|CARGO_BUILD_RUSTC_WRAPPER", re.I)
COMPILER = r"(?:CC|CXX|CMAKE_C(?:XX)?_COMPILER_LAUNCHER)"
CCACHE_ASSIGNMENT = re.compile(
    rf"(?:\b|-D\s*){COMPILER}(?::\w+)?\s*\+?=\s*"
    r"(?:[^\s;&|]*/ccache\b|ccache\b|\$\([^)]*\bccache\b|\$\{[^}]*\bccache\b|`[^`]*\bccache\b)",
    re.I,
)
IMAGE_DIGEST = re.compile(r"@sha256:[0-9a-f]{64}$")
SECRETS = re.compile(r"\bsecrets\s*(?:\.|\[|\))", re.I)
KEY_JOB_ACTIONS = ("actions/checkout", "actions/download-artifact", "actions/upload-artifact")
BUILD_TOOLS = re.compile(
    r"(?:^|[\s;&|(`$/])(?:cargo|rustup|rustc|pnpm|npm|npx|yarn|node|gradlew?|tauri|xcodebuild|xcrun|swift|make|cmake|"
    r"pip3?|apt-get|apt|brew|dpkg|flatpak-builder)(?=$|[\s;&|)`])",
    re.MULTILINE,
)
HOSTED = re.compile(r"^(?:ubuntu-(?:latest|\d\d\.\d\d)|macos-(?:latest|\d\d(?:-intel)?)|windows-(?:latest|\d{4}))$")
HOSTED_CHOICE = re.compile(r"^\$\{\{ (?:inputs\.\w+|needs\.([\w-]+)\.outputs\.(\w+)) == '\w+' && '([\w.-]+)' \|\| '([\w.-]+)' \}\}$")
HOSTED_MATRIX = re.compile(r"^\$\{\{ fromJSON\('(\{[^']*\})'\)\[matrix\.\w+\] \}\}$")
RELEASE_WRITES = ("contents", "id-token", "attestations", "packages")
HOSTED_DEFAULT = r"'ubuntu-\d\d\.\d\d'"
DEFAULTED = r"vars\.[A-Z0-9_]+ \|\| " + HOSTED_DEFAULT + r" \}\}$"
POOL_RUNNER = re.compile(r"^\$\{\{ " + DEFAULTED)
FORK_SAFE_RUNNER = re.compile(
    r"^\$\{\{ github\.event_name == 'pull_request' && github\.event\.pull_request\.head\.repo\.full_name != "
    r"github\.repository && " + HOSTED_DEFAULT + r" \|\| " + DEFAULTED
)
BUILD_RUNNER = re.compile(
    r"\$\{\{ fromJSON\((?:github\.ref != 'refs/heads/main' && )?needs\.([a-z-]+)\.outputs\.short-runner \|\| '\"ubuntu-24\.04\"'\) \}\}"
)
BUILD_RUNNER_OUTPUT = (
    "${{ steps.pool.outputs.short == 'true' && (github.event_name != 'pull_request' || "
    "github.event.pull_request.head.repo.full_name == github.repository && "
    "github.event.pull_request.user.type != 'Bot') && "
    "'{\"group\":\"dash-x64-build\",\"labels\":\"dash-x64-build\"}' || '\"ubuntu-24.04\"' }}"
)
# The output checks a pull request's origin; of the other events, these run only the repository's own code.
BUILD_RUNNER_EVENTS = {"push", "pull_request", "schedule", "workflow_dispatch"}
RUNS_WHEN_CANCELLED = re.compile(r"\balways\s*\(|(?<!!)\bcancelled\s*\(|!\s*(?:success|failure)\s*\(", re.I)
APP_TEST_WORKFLOWS = ("macos-qa.yml", "linux-smoke.yml", "rc-smoke.yml")
# `secrets` in any expression, also toJSON(secrets) and secrets[...].
ANY_SECRET = re.compile(r"\$\{\{(?:(?!\}\}).)*\bsecrets\b", re.I | re.S)
# The run's own token, by name or in the whole context.
RUN_TOKEN = re.compile(r"\$\{\{(?:(?!\}\}).)*\bgithub(?:\.token\b|\[|(?![\w.-]))", re.I | re.S)
STAND_IN = re.compile(r"\bupdate-test/")
SIGNING_WORKFLOWS = ("release-sign.yml", "release-sign-stable.yml", "release-publish-signed.yml", *TESTFLIGHT_WORKFLOWS)
BREW_PACKAGE_INSTALL = re.compile(
    r"(?:^|[;&|])[ \t]*(?:[A-Za-z_]\w*=[^\s;&|]*[ \t]+)*"
    r"brew[ \t]+(?:install|reinstall|upgrade)[ \t]+[^\n;&|]+",
    re.MULTILINE,
)


class Loader(yaml.SafeLoader):
    pass


# `on:` stays a string key (YAML 1.1 would read it as True); every scalar keeps its text.
Loader.yaml_implicit_resolvers = {
    k: [(tag, rx) for tag, rx in v if tag != "tag:yaml.org,2002:bool"]
    for k, v in yaml.SafeLoader.yaml_implicit_resolvers.items()
}


def load(path: pathlib.Path):
    return yaml.load(path.read_text(encoding="utf-8"), Loader=Loader)  # noqa: S506 (SafeLoader subclass)


def uses_sites(doc):
    """(where, uses, step-or-job mapping) for every `uses:` of a workflow or composite action."""
    if not isinstance(doc, dict):
        return
    jobs = doc.get("jobs")
    if isinstance(jobs, dict):
        for name, job in jobs.items():
            if not isinstance(job, dict):
                continue
            if "uses" in job:
                yield f"jobs.{name}", job["uses"], job
            for i, step in enumerate(job.get("steps") or []):
                if isinstance(step, dict) and "uses" in step:
                    yield f"jobs.{name}.steps[{i}]", step["uses"], step
    runs = doc.get("runs")
    if isinstance(runs, dict):
        for i, step in enumerate(runs.get("steps") or []):
            if isinstance(step, dict) and "uses" in step:
                yield f"runs.steps[{i}]", step["uses"], step


def has_ccache_command(script: str) -> bool:
    """Match the compiler word or its expansion, leaving later diagnostic prose alone."""
    # Shell quotes and escapes can split a single word, including the compiler name.
    joined = script.replace("\\\n", "").replace("$'", "'")
    return CCACHE_ASSIGNMENT.search(joined.translate(str.maketrans("", "", "'\"\\"))) is not None


def env_nodes(doc):
    """Every env mapping except strategy.matrix axes."""
    def walk(node, skip_strategy=False):
        if isinstance(node, dict):
            for key, value in node.items():
                if key == "env":
                    yield value
                elif not (skip_strategy and key == "strategy"):
                    yield from walk(value, skip_strategy=skip_strategy)
        elif isinstance(node, list):
            for value in node:
                yield from walk(value, skip_strategy=skip_strategy)

    if not isinstance(doc, dict):
        return
    for key, value in doc.items():
        if key == "env":
            yield value
        elif key == "jobs" and isinstance(value, dict):
            for job in value.values():
                yield from walk(job, skip_strategy=True)
        elif key != "strategy":
            yield from walk(value)


def guarded(condition: str) -> bool:
    """`inputs.cache == 'true'` is one term of a plain conjunction: no `||`, `!` or parentheses that could
    let the step run without it."""
    expr = condition.strip()
    if expr.startswith("${{") and expr.endswith("}}"):
        expr = expr[3:-2].strip()
    # Text mixed with an embedded `${{ }}` becomes a format() string, which is always true.
    if "${{" in expr or "}}" in expr:
        return False
    if "||" in expr or "(" in expr or ")" in expr or re.search(r"!(?!=)", expr):
        return False
    return any(GUARD.match(term.strip()) for term in expr.split("&&"))


def run_scripts(doc):
    """(where, script) for every `run:` of a workflow or composite action."""
    if not isinstance(doc, dict):
        return
    for name, job in (doc.get("jobs") or {}).items():
        if isinstance(job, dict):
            for i, step in enumerate(job.get("steps") or []):
                if isinstance(step, dict) and "run" in step:
                    yield f"jobs.{name}.steps[{i}]", str(step["run"])
    runs = doc.get("runs")
    if isinstance(runs, dict):
        for i, step in enumerate(runs.get("steps") or []):
            if isinstance(step, dict) and "run" in step:
                yield f"runs.steps[{i}]", str(step["run"])


LOCAL_SCRIPT = re.compile(r"(?<![A-Za-z0-9_/-])((?:\./)?(?:ci|scripts)/[A-Za-z0-9_./-]+\.sh)")


def signing_script_errors(root: pathlib.Path, script: str, seen: set[pathlib.Path] | None = None) -> list[str]:
    """Check local shell helpers reached by a signing workflow's run step."""
    seen = set() if seen is None else seen
    errors = []
    for name in LOCAL_SCRIPT.findall(script):
        path = (root / name).resolve()
        if path in seen or not path.is_file() or root not in path.parents:
            continue
        seen.add(path)
        text = path.read_text(encoding="utf-8")
        if BREW_PACKAGE_INSTALL.search(text.replace("\\\n", " ")):
            errors.append(f"{path.relative_to(root)}: a signing helper installs a package with Homebrew")
        errors.extend(signing_script_errors(root, text, seen))
    return errors


def local_target(root: pathlib.Path, ref: str) -> pathlib.Path | None:
    path = root / ref[2:]
    if path.suffix in (".yml", ".yaml"):
        return path
    for name in ("action.yml", "action.yaml"):
        if (path / name).is_file():
            return path / name
    return None


def with_of(site) -> dict:
    return site.get("with") if isinstance(site.get("with"), dict) else {}


def has_cache_steps(doc) -> bool:
    return any(str(ref).split("@", 1)[0].rstrip("/").lower() in CACHE_ACTIONS for _, ref, _ in uses_sites(doc))


def release_breaks(root: pathlib.Path, path: pathlib.Path, doc) -> list[str]:
    rel = path.relative_to(root)
    composite = isinstance(doc, dict) and "runs" in doc
    errors = []
    for where, ref, site in uses_sites(doc):
        ref = str(ref)
        with_ = with_of(site)
        action = ref.split("@", 1)[0].rstrip("/").lower()
        if action == "swatinem/rust-cache":
            errors.append(f"{rel}: {where}: restores a Rust cache ({ref})")
        elif action == "actions/setup-node" and (
            str(with_.get("cache") or "").strip()
            or str(with_.get("package-manager-cache", "false")).strip().lower() not in ("", "false")
        ):
            errors.append(f"{rel}: {where}: restores a package-manager cache (setup-node)")
        elif action == "actions/setup-go" and str(with_.get("cache", "true")).strip().lower() != "false":
            errors.append(f"{rel}: {where}: setup-go caches by default; set `cache: false`")
        elif action == "astral-sh/setup-uv":
            uv_cache = str(with_.get("enable-cache", "true")).strip().lower()
            if uv_cache != "false":
                errors.append(f"{rel}: {where}: setup-uv auto depends on the action and event. Release builds require an explicit `enable-cache: false`")
        elif action in CACHE_ACTIONS:
            if not (composite and guarded(str(site.get("if") or ""))):
                errors.append(f"{rel}: {where}: an Actions cache ({ref}) in a release build"
                              + (" not behind `if: inputs.cache == 'true' && …`" if composite else ""))
        elif "cache" in action.rsplit("/", 1)[-1]:
            errors.append(f"{rel}: {where}: a caching action ({ref}) in a release build")
        elif not ref.startswith("./") and str(with_.get("cache", "false")).strip().lower() not in ("", "false"):
            errors.append(f"{rel}: {where}: a cache input (`cache: {with_['cache']}`) in a release build")
    if isinstance(doc, dict):
        for name, job in (doc.get("jobs") or {}).items():
            if not isinstance(job, dict):
                continue
            images = []
            container = job.get("container")
            if container is not None:
                images.append(("container", container.get("image") if isinstance(container, dict) else container))
            for svc, spec in (job.get("services") or {}).items():
                images.append((f"services.{svc}", spec.get("image") if isinstance(spec, dict) else spec))
            for where, image in images:
                if not IMAGE_DIGEST.search(str(image or "")):
                    errors.append(f"{rel}: jobs.{name}.{where}: {image}: pin the image by @sha256 digest")
    for env in env_nodes(doc):
        if not isinstance(env, dict):
            errors.append(f"{rel}: env: expression-valued env mapping is not allowed in a release build")
            continue
        for key, val in env.items():
            key_s = str(key)
            if COMPILER_CACHE.search(key_s):
                errors.append(f"{rel}: env {key_s}: a compiler cache in a release build")
            elif re.fullmatch(COMPILER, key_s, re.I) and re.search(r"\bccache\b", str(val or ""), re.I):
                errors.append(f"{rel}: env {key_s}: ccache in a release build")
    for where, script in run_scripts(doc):
        if COMPILER_CACHE.search(script) or has_ccache_command(script):
            errors.append(f"{rel}: {where}: a run script sets up a compiler cache in a release build")
        if path.name in SIGNING_WORKFLOWS and BREW_PACKAGE_INSTALL.search(script.replace("\\\n", " ")):
            errors.append(f"{rel}: {where}: do not install packages with Homebrew in a signing job")
        if path.name in SIGNING_WORKFLOWS:
            errors.extend(f"{rel}: {where}: {error}" for error in signing_script_errors(root, script))
    return errors


def key_job_breaks(rel: pathlib.PurePath, doc) -> list[str]:
    """Rule 5, for release.yml."""
    errors = []
    if not isinstance(doc, dict):
        return errors

    def writes(perms) -> bool:
        if isinstance(perms, str):
            return perms.strip() == "write-all"
        return isinstance(perms, dict) and any(str(v).strip() == "write" for v in perms.values())

    def writes_only_actions(perms) -> bool:
        return isinstance(perms, dict) and [k for k, v in perms.items() if str(v).strip() == "write"] == ["actions"]

    if writes(doc.get("permissions")):
        errors.append(f"{rel}: permissions: the workflow grants a write permission; only the publish job may")
    for name, job in (doc.get("jobs") or {}).items():
        if not isinstance(job, dict):
            continue
        perms = job.get("permissions")
        runs_writer = name in ("preempt", "again")
        if writes(perms) and name != "publish" and not (runs_writer and writes_only_actions(perms)):
            errors.append(f"{rel}: jobs.{name}: grants a write permission; only the publish job may "
                          "(and preempt and again only actions: write)")
        keyed = "environment" in job
        restricted = keyed or runs_writer
        if runs_writer and keyed:
            errors.append(f"{rel}: jobs.{name}: holds actions: write, so it runs in no environment")
        if "secrets" in job:  # a reusable-workflow call: `secrets: inherit` or a mapping hands the callee secrets
            errors.append(f"{rel}: jobs.{name}.secrets: hands secrets to a reusable workflow; only a step's env in a "
                          "job in an environment may name one")
        for key, val in job.items():
            if key != "steps" and SECRETS.search(yaml.safe_dump(val)):
                errors.append(f"{rel}: jobs.{name}.{key}: names a secret outside a step's env")
        for i, step in enumerate(job.get("steps") or []):
            if not isinstance(step, dict):
                continue
            where = f"{rel}: jobs.{name}.steps[{i}]"
            for key, val in step.items():
                if SECRETS.search(yaml.safe_dump(val)) and (key != "env" or not keyed):
                    errors.append(f"{where}: names a secret " + ("outside its env" if keyed else "in a job outside the release-signing environment"))
            if not restricted:
                continue
            if "uses" in step:
                action = str(step["uses"]).split("@", 1)[0].rstrip("/").lower()
                if action not in KEY_JOB_ACTIONS:
                    errors.append(f"{where}: {step['uses']}: a job in an environment, preempt or again uses only checkout and "
                                  "the artifact actions")
                if name == "again" and action == "actions/checkout" and (step.get("with") or {}).get("ref") != "main":
                    errors.append(f"{where}: again checks out main, so that only main's script gets its write permission")
            if "run" in step and BUILD_TOOLS.search(str(step["run"]).replace("\\\n", " ")):
                errors.append(f"{where}: a job in an environment, preempt or again builds nothing: "
                              f"{BUILD_TOOLS.search(str(step['run'])).group(0).strip()}")
    return errors


def hosted_matrix(runner: str) -> bool:
    m = HOSTED_MATRIX.match(runner)
    return bool(m) and all(HOSTED.match(str(v)) for v in json.loads(m[1]).values())


def hosted_choice(runner: str, job, doc) -> bool:
    m = HOSTED_CHOICE.match(runner)
    if not m or not all(HOSTED.match(label) for label in m.groups()[2:]):
        return False
    if not m[1]:
        return True
    # GitHub reads an output that doesn't exist as empty, and would take the second label without a word.
    needs = job.get("needs") or []
    source = (doc.get("jobs") or {}).get(m[1])
    outputs = source.get("outputs") if isinstance(source, dict) else None
    return m[1] in ([needs] if isinstance(needs, str) else needs) and isinstance(outputs, dict) and m[2] in outputs


def release_writes(perms) -> bool:
    if isinstance(perms, dict):
        return any(str(perms.get(k)).strip() == "write" for k in RELEASE_WRITES)
    return str(perms).strip() == "write-all"


def build_runner(runner: str, doc) -> bool:
    match = BUILD_RUNNER.fullmatch(runner)
    if not match:
        return False
    source = (doc.get("jobs") or {}).get(match[1])
    outputs = source.get("outputs") if isinstance(source, dict) else None
    output = outputs.get("short-runner") if isinstance(outputs, dict) else None
    on = doc.get("on") or ()
    if not set([on] if isinstance(on, str) else on) <= BUILD_RUNNER_EVENTS:
        return False
    return " ".join(str(output).split()) == BUILD_RUNNER_OUTPUT


def runner_breaks(rel: pathlib.PurePath, doc, release: bool) -> list[str]:
    """Rule 6."""
    errors = []
    if not isinstance(doc, dict):
        return errors
    on = doc.get("on")
    on = [on] if isinstance(on, str) else on or []
    forks = "pull_request" in on or "workflow_call" in on
    for name, job in (doc.get("jobs") or {}).items():
        if not isinstance(job, dict):
            continue
        if "uses" in job and not str(job["uses"]).startswith("./"):
            errors.append(f"{rel}: jobs.{name}.uses: {job['uses']}: its runners cannot be checked here; call a local workflow")
        if "uses" in job and not release and release_writes(job.get("permissions", doc.get("permissions"))):
            errors.append(f"{rel}: jobs.{name}.permissions: hands a release write permission to a reusable workflow")
        if "runs-on" not in job:
            continue
        runner = job["runs-on"] if isinstance(job["runs-on"], str) else yaml.safe_dump(job["runs-on"])
        where = f"{rel}: jobs.{name}.runs-on"
        keyed = "environment" in job or release_writes(job.get("permissions", doc.get("permissions")))
        if release or keyed or SECRETS.search(yaml.safe_dump([doc.get("env"), job])):
            if not (HOSTED.match(runner) or hosted_choice(runner, job, doc)):
                errors.append(f"{where}: {runner}: a release job, or one with an environment, a secret or a release write "
                              "permission, names its GitHub-hosted runner literally")
        elif not (HOSTED.match(runner) or hosted_choice(runner, job, doc) or hosted_matrix(runner) or build_runner(runner, doc)
                  or (FORK_SAFE_RUNNER if forks else POOL_RUNNER).match(runner)):
            errors.append(f"{where}: {runner}: name a GitHub-hosted runner, or use `vars.X || 'ubuntu-24.04'`"
                          + (", and the hosted runner for a fork's pull request" if forks else ""))
        elif (HOSTED.match(runner) or hosted_choice(runner, job, doc) or hosted_matrix(runner) or build_runner(runner, doc)) and RUNS_WHEN_CANCELLED.search(str(job.get("if") or "")):
            errors.append(f"{where}: {runner}: this job runs in a cancelled run too, so it takes the light pool through "
                          "a variable with a hosted default")
    return errors


def release_publish_gate_breaks(rel: pathlib.PurePath, doc) -> list[str]:
    """In release.yml, script-tests-macos must gate publish whenever both jobs are defined."""
    errors = []
    if not isinstance(doc, dict):
        return errors
    jobs = doc.get("jobs")
    if not isinstance(jobs, dict):
        return errors
    publish = jobs.get("publish")
    if not isinstance(publish, dict) or "script-tests-macos" not in jobs:
        return errors
    needs = publish.get("needs")
    if isinstance(needs, str):
        needs_list = [needs]
    elif isinstance(needs, list):
        needs_list = [str(n) for n in needs]
    else:
        needs_list = []
    if "script-tests-macos" not in needs_list:
        errors.append(f"{rel}: jobs.publish.needs: must include script-tests-macos")
    cond = str(publish.get("if") or "")
    if not re.search(r"\bneeds\.script-tests-macos\.result\s*==\s*'success'", cond):
        errors.append(
            f"{rel}: jobs.publish.if: must require needs.script-tests-macos.result == 'success'"
        )
    return errors


def nightly_release_check_breaks(root: pathlib.Path, rel: pathlib.PurePath, doc) -> list[str]:
    """In nightly.yml, release-check must run invite_create_gate (--ignored) when that test exists."""
    errors = []
    if not isinstance(doc, dict):
        return errors
    if not (root / "rust/bin/dwcli/tests/invite_create_gate.rs").is_file():
        return errors
    jobs = doc.get("jobs")
    if not isinstance(jobs, dict):
        return errors
    rc = jobs.get("release-check")
    if not isinstance(rc, dict):
        return errors
    runs = [
        str(step["run"])
        for step in (rc.get("steps") or [])
        if isinstance(step, dict) and "run" in step
    ]
    if not any(
        re.search(r"(?:^|\s)--test\s+invite_create_gate\b", r) and re.search(r"(?:^|\s)--ignored\b", r)
        for r in runs
    ):
        errors.append(
            f"{rel}: jobs.release-check: must run dwcli's invite_create_gate release check (--ignored)"
        )
    return errors


def strings(node):
    """Every key and value of a parsed file, as text."""
    if isinstance(node, dict):
        for k, v in node.items():
            yield str(k)
            yield from strings(v)
    elif isinstance(node, list):
        for v in node:
            yield from strings(v)
    elif node is not None:
        yield str(node)


def app_test_breaks(rel: pathlib.PurePath, doc) -> list[str]:
    """Rule 7: what a workflow that runs the released app may reach, and who may use the stand-in for github.com."""
    if not (rel.parent.name == "workflows" and rel.name in APP_TEST_WORKFLOWS):
        if any(STAND_IN.search(s) for s in strings(doc)):
            return [f"{rel}: only the app tests ({', '.join(APP_TEST_WORKFLOWS)}) may use ci/update-test/"]
        return []
    if not isinstance(doc, dict):
        return [f"{rel}: not a workflow"]
    errors = []
    if any(ANY_SECRET.search(s) for s in strings(doc)):
        errors.append(f"{rel}: this workflow runs a downloaded app and may name no secret")
    jobs = doc.get("jobs") if isinstance(doc.get("jobs"), dict) else {}
    for where, holder in [("the workflow", doc)] + [(f"jobs.{n}", j) for n, j in jobs.items() if isinstance(j, dict)]:
        if any(RUN_TOKEN.search(s) for s in strings(holder.get("env"))):
            errors.append(f"{rel}: {where}: env: give the token to the steps that need it: a downloaded app inherits this one")
        if where != "the workflow" and "permissions" not in holder:
            continue
        granted = holder.get("permissions")
        if not isinstance(granted, dict) or any(v not in ("read", "none") for v in granted.values()):
            errors.append(f"{rel}: {where}: permissions: name each one, with nothing but `read` or `none`: a downloaded app runs here")
    for name, job in jobs.items():
        for key in ("environment", "secrets", "uses"):
            if isinstance(job, dict) and key in job:
                errors.append(f"{rel}: jobs.{name}.{key}: not in a workflow that runs a downloaded app")
    return errors


def playwright_image_breaks(root: pathlib.Path, docs: dict) -> list[str]:
    """Every Playwright container image matches package.json's @playwright/test version and shares one @sha256 digest with e2e-docker.sh."""
    pkg = root / "apps/desktop/package.json"
    if not pkg.is_file():
        return []
    want = (json.loads(pkg.read_text(encoding="utf-8")).get("devDependencies") or {}).get("@playwright/test")
    if not isinstance(want, str) or not want:
        return []
    expected = re.compile(rf"^mcr\.microsoft\.com/playwright:v{re.escape(want)}-noble@(sha256:[0-9a-f]{{64}})$")
    errors = []
    digests = {}
    for path, doc in sorted(docs.items()):
        if not isinstance(doc, dict) or path.parent.name != "workflows":
            continue
        rel = path.relative_to(root)
        for name, job in (doc.get("jobs") or {}).items():
            if not isinstance(job, dict):
                continue
            container = job.get("container")
            if container is None:
                continue
            image = str((container.get("image") if isinstance(container, dict) else container) or "")
            if not image.startswith("mcr.microsoft.com/playwright"):
                continue
            m = expected.match(image)
            if not m:
                errors.append(
                    f"{rel}: jobs.{name}.container: {image}: pin mcr.microsoft.com/playwright:v{want}-noble@sha256:<digest>"
                )
            else:
                digests[f"{rel}: jobs.{name}"] = m.group(1)
    docker_script = root / "apps/desktop/scripts/e2e-docker.sh"
    if docker_script.is_file():
        text = docker_script.read_text(encoding="utf-8")
        dm = re.search(r'^playwright_digest="?(sha256:[0-9a-f]{64})"?$', text, re.M)
        if not dm or 'image="mcr.microsoft.com/playwright:v${playwright}-noble@${playwright_digest}"' not in text:
            errors.append(
                "apps/desktop/scripts/e2e-docker.sh: pin mcr.microsoft.com/playwright:v${playwright}-noble@${playwright_digest} with a sha256 digest"
            )
        else:
            digests["apps/desktop/scripts/e2e-docker.sh"] = dm.group(1)
    if len(set(digests.values())) > 1:
        summary = ", ".join(f"{k}={v}" for k, v in sorted(digests.items()))
        errors.append(f"Playwright image @sha256 digest mismatch: {summary}")
    return errors


def lint(root: pathlib.Path) -> list[str]:
    errors = []
    github = root / ".github"
    files = sorted(p for p in github.rglob("*") if p.suffix in (".yml", ".yaml") and p.is_file())
    if not files:
        return [f"{github}: no workflow or action files found"]
    docs = {}
    for path in files:
        rel = path.relative_to(root)
        try:
            docs[path] = load(path)
        except yaml.YAMLError as e:
            errors.append(f"{rel}: not YAML: {e}")
            continue
        for where, ref, _ in uses_sites(docs[path]):
            ref = str(ref).strip()
            if ref.startswith("./"):
                continue
            if ref.startswith("docker://"):
                if not DOCKER.match(ref):
                    errors.append(f"{rel}: {where}: {ref}: pin the image by @sha256 digest")
            elif not PINNED.match(ref):
                errors.append(f"{rel}: {where}: {ref}: pin the action to a full commit SHA")

    for path, doc in docs.items():
        errors += app_test_breaks(path.relative_to(root), doc)

    # The release workflows and every local action or workflow they reach.
    todo = [github / "workflows" / name for name in RELEASE_WORKFLOWS if (github / "workflows" / name).is_file()]
    seen = set()
    while todo:
        path = todo.pop()
        if path in seen:
            continue
        seen.add(path)
        if path not in docs:
            errors.append(f"{path.relative_to(root)}: used by a release workflow but missing or unreadable")
            continue
        errors += release_breaks(root, path, docs[path])
        errors += runner_breaks(path.relative_to(root), docs[path], release=True)
        if path.name == "release.yml" and path.parent.name == "workflows":
            errors += key_job_breaks(path.relative_to(root), docs[path])
            errors += release_publish_gate_breaks(path.relative_to(root), docs[path])
        for where, ref, site in uses_sites(docs[path]):
            ref = str(ref).strip()
            if ref.startswith("./"):
                target = local_target(root, ref)
                if target is None:
                    errors.append(f"{path.relative_to(root)}: {where}: {ref}: no such local action")
                    continue
                if target in docs and has_cache_steps(docs[target]) and str(with_of(site).get("cache")) != "false":
                    errors.append(f"{path.relative_to(root)}: {where}: {ref} has Actions cache steps: "
                                  "call it with `cache: 'false'`")
                todo.append(target)
    for path in docs.keys() - seen:
        errors += runner_breaks(path.relative_to(root), docs[path], release=False)
    nightly = github / "workflows" / "nightly.yml"
    if nightly in docs:
        errors += nightly_release_check_breaks(root, nightly.relative_to(root), docs[nightly])
    errors += playwright_image_breaks(root, docs)
    return errors


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--root", default=pathlib.Path(__file__).resolve().parents[2], type=pathlib.Path)
    root = ap.parse_args().root.resolve()
    errors = lint(root)
    for e in errors:
        print(f"::error::workflow-lint: {e}", file=sys.stderr)
    if errors:
        return 1
    print("workflow-lint: action pins, signing tools, release cache, key-job, runner and app-test rules passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
