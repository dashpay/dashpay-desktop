#!/usr/bin/env python3
"""Pre-resolution SwiftPM Package.resolved seeding, cleanup, and post-build verification (#2283).

Subcommands:
  seed     Find every Package.swift in an iOS cargo-metadata graph, back up any
           pre-existing Package.resolved, record a cleanup journal before
           writing, and seed a Package.resolved v2 pinning the remote package.
  restore  Replay the journal in reverse: restore backed-up lockfiles and remove
           files created by this invocation. Never exits non-zero just because a
           seeded path lives outside the repo checkout.
  verify   Verify every seeded lockfile AND build-time SwiftPM evidence
           (workspace-state.json and build-written/rewritten Package.resolved).
           Fails closed if only untouched pre-written seeds exist.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import pathlib
import shutil
import subprocess
import sys

PRUNE_DIRS = {"hostedtoolcache", "Library", ".git", "node_modules"}


def canonical_repo_url(url: str) -> str:
    loc = url.strip().lower().rstrip("/")
    return loc[:-4] if loc.endswith(".git") else loc


def swiftpm_identity(url: str) -> str:
    """SwiftPM v2 PackageIdentity derived from the repository URL."""
    loc = canonical_repo_url(url)
    return loc.rsplit("/", 1)[-1]


def file_sha256(path: pathlib.Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def parse_pins(spec: str) -> dict[str, str]:
    parts = spec.split()
    if not parts or len(parts) % 2 != 0:
        sys.exit("::error::ios-swift-pins: invalid --pins specification")
    return {canonical_repo_url(parts[i]): parts[i + 1] for i in range(0, len(parts), 2)}


def cmd_seed(args: argparse.Namespace) -> int:
    meta = json.loads(pathlib.Path(args.metadata).read_text(encoding="utf-8"))
    identity = swiftpm_identity(args.url)
    resolved_doc = (
        json.dumps(
            {
                "pins": [
                    {
                        "identity": identity,
                        "kind": "remoteSourceControl",
                        "location": args.url,
                        "state": {
                            "revision": args.rev,
                            "version": args.version,
                        },
                    }
                ],
                "version": 2,
            },
            indent=2,
        )
        + "\n"
    )
    resolved_bytes = resolved_doc.encode("utf-8")
    seed_sha = hashlib.sha256(resolved_bytes).hexdigest()

    targets: list[pathlib.Path] = []
    seen: set[pathlib.Path] = set()
    for pkg in meta.get("packages", []):
        pkg_dir = pathlib.Path(pkg["manifest_path"]).parent
        if not pkg_dir.exists():
            continue
        for ps in sorted(pkg_dir.rglob("Package.swift")):
            if ".build" in ps.parts or "target" in ps.parts:
                continue
            target = ps.parent / "Package.resolved"
            if target in seen:
                continue
            seen.add(target)
            targets.append(target)

    if not targets:
        sys.exit(
            "::error::ios-release-build: found no Swift Package.swift in the iOS dependency graph to pin"
        )

    backup_dir = pathlib.Path(args.backup_dir)
    backup_dir.mkdir(parents=True, exist_ok=True)
    journal_path = pathlib.Path(args.journal)
    journal_path.parent.mkdir(parents=True, exist_ok=True)

    with journal_path.open("a", encoding="utf-8") as jfh:
        for idx, target in enumerate(targets):
            if target.exists() or target.is_symlink():
                backup = backup_dir / f"{idx}.Package.resolved"
                shutil.copyfile(target, backup)
                entry = {
                    "action": "restore",
                    "path": str(target),
                    "backup": str(backup),
                    "seed_sha256": seed_sha,
                }
            else:
                entry = {
                    "action": "remove",
                    "path": str(target),
                    "seed_sha256": seed_sha,
                }
            # Record cleanup action BEFORE mutating the target so a mid-loop
            # failure still rolls back every modified lockfile on EXIT.
            jfh.write(json.dumps(entry) + "\n")
            jfh.flush()
            os.fsync(jfh.fileno())

            target.write_bytes(resolved_bytes)
            st = target.stat()
            jfh.write(
                json.dumps(
                    {
                        "action": "seeded_stat",
                        "path": str(target),
                        "seed_mtime_ns": st.st_mtime_ns,
                        "seed_sha256": seed_sha,
                    }
                )
                + "\n"
            )
            jfh.flush()
            print(target)

    return 0


def read_journal(journal_path: pathlib.Path) -> list[dict]:
    if not journal_path.exists():
        return []
    entries = []
    for line in journal_path.read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line:
            entries.append(json.loads(line))
    return entries


def cmd_restore(args: argparse.Namespace) -> int:
    entries = read_journal(pathlib.Path(args.journal))
    # Keep the earliest cleanup action per path so multiple entries never clobber the original backup.
    actions: dict[str, dict] = {}
    for entry in entries:
        if entry.get("action") in ("restore", "remove"):
            actions.setdefault(entry["path"], entry)
    for path_str in reversed(list(actions.keys())):
        entry = actions[path_str]
        target = pathlib.Path(path_str)
        if entry["action"] == "restore":
            backup = pathlib.Path(entry["backup"])
            shutil.copyfile(backup, target)
        elif entry["action"] == "remove":
            target.unlink(missing_ok=True)
    return 0


def check_pin(
    pins: dict[str, str],
    source_path: pathlib.Path,
    label: str,
    raw_loc: str,
    rev: str | None,
    version: str | None,
) -> str:
    loc = canonical_repo_url(raw_loc)
    print(f"ios-release-build: {source_path}: {label} {loc} {version} {rev}")
    expected = pins.get(loc)
    if not loc or expected is None or expected != rev:
        sys.exit(
            f"::error::ios-release-build: {source_path} resolves {loc or '<empty>'} at {rev}, "
            f"not a pinned revision ({expected})"
        )
    return loc


def walk_artifacts(
    roots: list[pathlib.Path],
) -> tuple[list[pathlib.Path], list[pathlib.Path]]:
    resolved_files: list[pathlib.Path] = []
    workspace_files: list[pathlib.Path] = []
    seen_res: set[pathlib.Path] = set()
    seen_ws: set[pathlib.Path] = set()

    for root in roots:
        if not root.exists():
            continue
        for dirpath, dirnames, filenames in os.walk(root):
            base = pathlib.Path(dirpath)
            # Prune non-build system caches and checked-out dependency trees.
            dirnames[:] = [
                d
                for d in dirnames
                if d not in PRUNE_DIRS
                and not (d == "checkouts" and (base / "workspace-state.json").exists())
                and not (d == "checkouts" and base.name == ".build")
            ]
            if "Package.resolved" in filenames:
                p = (base / "Package.resolved").resolve()
                if p not in seen_res:
                    seen_res.add(p)
                    resolved_files.append(p)
            if "workspace-state.json" in filenames:
                p = (base / "workspace-state.json").resolve()
                if p not in seen_ws:
                    seen_ws.add(p)
                    workspace_files.append(p)

    return sorted(resolved_files), sorted(workspace_files)


def verify_workspace_state(
    ws_path: pathlib.Path, pins: dict[str, str]
) -> set[str]:
    proven: set[str] = set()
    doc = json.loads(ws_path.read_text(encoding="utf-8"))
    deps = (doc.get("object") or {}).get("dependencies") or []
    for dep in deps:
        pkg_ref = dep.get("packageRef") or {}
        state = dep.get("state") or {}
        kind = (pkg_ref.get("kind") or "").lower()
        checkout_state = state.get("checkoutState")
        if kind in ("filesystem", "localsourcecontrol") and not checkout_state:
            continue
        raw_loc = pkg_ref.get("location") or pkg_ref.get("path") or ""
        rev = (checkout_state or {}).get("revision")
        ver = (checkout_state or {}).get("version")
        label = pkg_ref.get("identity") or pkg_ref.get("name") or "workspace-dep"
        loc = check_pin(pins, ws_path, label, raw_loc, rev, ver)

        subpath = dep.get("subpath")
        if subpath:
            checkout_dir = ws_path.parent / "checkouts" / subpath
            if (checkout_dir / ".git").exists():
                head = subprocess.check_output(
                    ["git", "-C", str(checkout_dir), "rev-parse", "HEAD"],
                    text=True,
                ).strip()
                if head != rev:
                    sys.exit(
                        f"::error::ios-release-build: {checkout_dir} HEAD is {head}, "
                        f"expected pinned revision {rev}"
                    )
        proven.add(loc)
    return proven


def verify_resolved_file(
    path: pathlib.Path, pins: dict[str, str]
) -> set[str]:
    seen: set[str] = set()
    doc = json.loads(path.read_text(encoding="utf-8"))
    entries = doc.get("pins") or (doc.get("object") or {}).get("pins") or []
    for p in entries:
        # Keyed by repository: v1 uses "package" ("SwiftRs"), v2 uses URL-derived "identity" ("swift-rs").
        raw_loc = p.get("location") or p.get("repositoryURL") or ""
        state = p.get("state") or {}
        rev = state.get("revision")
        ver = state.get("version")
        label = p.get("identity") or p.get("package") or "pin"
        loc = check_pin(pins, path, label, raw_loc, rev, ver)
        seen.add(loc)
    return seen


def cmd_verify(args: argparse.Namespace) -> int:
    pins = parse_pins(args.pins)
    marker_mtime = pathlib.Path(args.marker).stat().st_mtime_ns

    seeded_meta: dict[pathlib.Path, tuple[int | None, str | None]] = {}
    for entry in read_journal(pathlib.Path(args.journal)):
        p = pathlib.Path(entry["path"]).resolve()
        if entry.get("action") == "seeded_stat":
            seeded_meta[p] = (entry.get("seed_mtime_ns"), entry.get("seed_sha256"))
        elif entry.get("action") in ("restore", "remove") and p not in seeded_meta:
            seeded_meta[p] = (None, entry.get("seed_sha256"))

    roots = [pathlib.Path(r) for r in args.search_root]
    found_resolved, found_workspaces = walk_artifacts(roots)

    build_proven: set[str] = set()
    checked_resolved: set[pathlib.Path] = set()

    # 1. Verify every SwiftPM workspace-state.json written during the archive build.
    for ws in found_workspaces:
        try:
            st = ws.stat()
        except OSError:
            continue
        if st.st_mtime_ns < marker_mtime:
            continue
        build_proven |= verify_workspace_state(ws, pins)

    # 2. Verify every Package.resolved written/modified during the build, plus all seeded lockfiles.
    all_resolved = sorted(set(found_resolved) | set(seeded_meta.keys()))
    for path in all_resolved:
        if not path.exists():
            continue
        try:
            st = path.stat()
        except OSError:
            continue
        is_seeded = path in seeded_meta
        if not is_seeded and st.st_mtime_ns < marker_mtime:
            continue
        checked_resolved.add(path)
        locs = verify_resolved_file(path, pins)

        if not is_seeded:
            build_proven |= locs
        else:
            seed_mtime, seed_sha = seeded_meta[path]
            cur_sha = file_sha256(path)
            if cur_sha != seed_sha or (seed_mtime is not None and st.st_mtime_ns > seed_mtime):
                build_proven |= locs

    if not checked_resolved and not build_proven:
        sys.exit(
            "::error::ios-release-build: the build wrote no Package.resolved or workspace-state.json: "
            "cannot check the Swift pins"
        )

    missing = sorted(set(pins.keys()) - build_proven)
    if missing:
        sys.exit(
            "::error::ios-release-build: no build-time SwiftPM evidence (workspace-state.json or "
            f"build-written Package.resolved) proved {', '.join(missing)}; untouched pre-seeded "
            "lockfiles alone do not verify what the archive resolved"
        )

    return 0


def main() -> int:
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)

    s_seed = sub.add_parser("seed")
    s_seed.add_argument("--metadata", required=True)
    s_seed.add_argument("--journal", required=True)
    s_seed.add_argument("--backup-dir", required=True)
    s_seed.add_argument("--url", required=True)
    s_seed.add_argument("--rev", required=True)
    s_seed.add_argument("--version", required=True)
    s_seed.set_defaults(func=cmd_seed)

    s_restore = sub.add_parser("restore")
    s_restore.add_argument("--journal", required=True)
    s_restore.set_defaults(func=cmd_restore)

    s_verify = sub.add_parser("verify")
    s_verify.add_argument("--pins", required=True)
    s_verify.add_argument("--marker", required=True)
    s_verify.add_argument("--journal", required=True)
    s_verify.add_argument("--search-root", action="append", required=True)
    s_verify.set_defaults(func=cmd_verify)

    args = ap.parse_args()
    return args.func(args)


if __name__ == "__main__":
    sys.exit(main())
