#!/usr/bin/env python3
"""Supply-chain guards for workflows, dependency manifests and lockfiles.

Run from `make lint` (and so from the PR workflow). Read-only: reports every problem it finds and exits 1.
"""

import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
WORKFLOWS = ROOT / ".github" / "workflows"
CARGO_COMMANDS = re.compile(r"\bcargo\s+(?:build|test|check|run|tree|metadata|clippy|doc|install|fetch)\b")
SKIP_DIRS = {"target", "build", "dist", ".git", "node_modules"}


def workflows():
    return sorted(WORKFLOWS.glob("*.yml")) + sorted(WORKFLOWS.glob("*.yaml"))


def check_action_pins():
    for wf in workflows():
        for number, line in enumerate(wf.read_text(encoding="utf-8").splitlines(), 1):
            stripped = line.lstrip()
            if stripped.startswith("#"):
                continue
            match = re.match(r"\s*-?\s*uses:\s*([^\s#]+)", line)
            if not match:
                continue
            ref = match.group(1)
            if "@" not in ref:
                yield f"{wf.relative_to(ROOT)}:{number}: action has no commit pin: {ref}"
                continue
            pin = ref.rsplit("@", 1)[1]
            if not re.fullmatch(r"[0-9a-f]{40}", pin):
                yield f"{wf.relative_to(ROOT)}:{number}: action is not pinned to a full commit SHA: {ref}"


def check_locked_cargo():
    for wf in workflows():
        for number, line in enumerate(wf.read_text(encoding="utf-8").splitlines(), 1):
            stripped = line.lstrip()
            if stripped.startswith("#"):
                continue
            if CARGO_COMMANDS.search(line) and "--locked" not in line:
                yield f"{wf.relative_to(ROOT)}:{number}: cargo command does not pass --locked: {line.strip()}"


def manifests():
    for path in sorted(ROOT.rglob("Cargo.toml")):
        if any(part in SKIP_DIRS for part in path.relative_to(ROOT).parts):
            continue
        yield path


def check_manifests():
    for manifest in manifests():
        rel = manifest.relative_to(ROOT)
        if not manifest.with_name("Cargo.lock").exists():
            yield f"{rel}: missing sibling Cargo.lock"
        text = manifest.read_text(encoding="utf-8")
        if re.search(r'version\s*=\s*"\*"', text):
            yield f"{rel}: wildcard dependency version ('*') is not allowed"
        if re.search(r"^\s*git\s*=\s*", text, re.M):
            yield f"{rel}: git dependency is not pinned to a reviewed release"
    if not (ROOT / "android" / "app" / "gradle.lockfile").exists():
        yield "android/app/gradle.lockfile: missing"
    package_swift = ROOT / "Package.swift"
    if package_swift.exists() and re.search(r"\.package\s*\(", package_swift.read_text(encoding="utf-8")):
        yield "Package.swift: remote Swift package dependencies are not reviewed here"
    if not (ROOT / "shared" / "web" / "LICENSES.txt").exists():
        yield "shared/web/LICENSES.txt: missing (web assets must record their licenses)"


def main():
    problems = []
    problems.extend(check_action_pins())
    problems.extend(check_locked_cargo())
    problems.extend(check_manifests())
    if problems:
        for problem in problems:
            print(problem)
        return 1
    print("Supply-chain checks passed.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
