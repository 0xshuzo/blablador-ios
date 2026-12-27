#!/usr/bin/env python3
"""Supply-chain guards for workflows, dependency manifests and lockfiles.

Run from `make lint` (and so from the PR workflow). Read-only: reports every problem it finds and exits 1.
"""

import re
import sys
try:
    import tomllib
except ModuleNotFoundError:  # Python < 3.11: fall back to a light check below.
    tomllib = None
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


CARGO_SUBCOMMANDS = {"build", "test", "check", "run", "tree", "metadata", "clippy", "doc", "install", "fetch"}
GLOBAL_FLAGS_WITH_VALUE = {"--config", "-Z", "--color", "--target-dir"}


def cargo_invocations(command):
    """Yield (invocation, has_locked) for each cargo command in a shell line, handling global flags and segments."""
    for segment in re.split(r"&&|\|\||;|\|", command):
        tokens = segment.split()
        for i, token in enumerate(tokens):
            if token.rsplit("/", 1)[-1] != "cargo":
                continue
            j = i + 1
            while j < len(tokens):
                t = tokens[j]
                if t.startswith("+"):
                    j += 1
                elif t in GLOBAL_FLAGS_WITH_VALUE:
                    j += 2
                elif t.startswith("-"):
                    j += 1
                elif t in CARGO_SUBCOMMANDS:
                    yield (" ".join(tokens[i:j + 1]), "--locked" in tokens[j + 1:])
                    break
                else:
                    break


def check_locked_cargo():
    for wf in workflows():
        text = wf.read_text(encoding="utf-8")
        # Join backslash continuations so a multi-line command is checked as one command.
        logical = []
        buffer = ""
        for number, raw in enumerate(text.splitlines(), 1):
            stripped = raw.split("#", 1)[0].rstrip()
            if stripped.endswith("\\"):
                buffer += stripped[:-1] + " "
                continue
            logical.append((number, buffer + stripped))
            buffer = ""
        if buffer:
            logical.append((len(text.splitlines()), buffer))
        for number, line in logical:
            for invocation, locked in cargo_invocations(line):
                if not locked:
                    # The Xbox UWP build adds the standard library through -Z build-std; those crates are not in the
                    # Xbox lockfile, so --locked cannot be used there.
                    if "-Z build-std" in line and wf.name == "xbox.yml":
                        continue
                    yield f"{wf.relative_to(ROOT)}:{number}: cargo command does not pass --locked: {invocation}"


def manifests():
    for path in sorted(ROOT.rglob("Cargo.toml")):
        if any(part in SKIP_DIRS for part in path.relative_to(ROOT).parts):
            continue
        yield path


DEP_SECTIONS = ("dependencies", "dev-dependencies", "build-dependencies")


def dependency_tables(document):
    """Every dependency table: plain, dev/build, target-specific and workspace."""
    tables = []
    if isinstance(document.get("workspace"), dict) and isinstance(document["workspace"].get("dependencies"), dict):
        tables.append(("workspace.dependencies", document["workspace"]["dependencies"]))
    for section in DEP_SECTIONS:
        if isinstance(document.get(section), dict):
            tables.append((section, document[section]))
    target = document.get("target")
    if isinstance(target, dict):
        for target_name, target_table in target.items():
            if not isinstance(target_table, dict):
                continue
            for section in DEP_SECTIONS:
                if isinstance(target_table.get(section), dict):
                    tables.append((f"target.{target_name}.{section}", target_table[section]))
    patch = document.get("patch")
    if isinstance(patch, dict):
        for source, table in patch.items():
            if isinstance(table, dict):
                tables.append((f"patch.{source}", table))
    if isinstance(document.get("replace"), dict):
        tables.append(("replace", document["replace"]))
    return tables


def check_manifests():
    for manifest in manifests():
        rel = manifest.relative_to(ROOT)
        if not manifest.with_name("Cargo.lock").exists():
            yield f"{rel}: missing sibling Cargo.lock"
        text = manifest.read_text(encoding="utf-8")
        if tomllib is None:
            # Minimal fallback for Python 3.9/3.10: catch wildcard and git specs anywhere in the manifest.
            if re.search(r'version\s*=\s*"[^"]*\*', text):
                yield f"{rel}: wildcard dependency version is not allowed"
            if re.search(r"\bgit\s*=", text):
                yield f"{rel}: git dependencies are not allowed"
            continue
        try:
            document = tomllib.loads(text)
        except tomllib.TOMLDecodeError as error:
            yield f"{rel}: cannot parse Cargo.toml: {error}"
            continue
        for section, table in dependency_tables(document):
            for name, spec in table.items():
                if isinstance(spec, str):
                    version, details = spec, {}
                elif isinstance(spec, dict):
                    version, details = spec.get("version", ""), spec
                else:
                    yield f"{rel}: {section}.{name}: unsupported dependency specification"
                    continue
                if version and ("*" in version or version.strip() == ""):
                    yield f"{rel}: {section}.{name}: wildcard dependency version {version!r} is not allowed"
                if "git" in details:
                    yield f"{rel}: {section}.{name}: git dependencies are not allowed (use a released version)"
    if not (ROOT / "android" / "app" / "gradle.lockfile").exists():
        yield "android/app/gradle.lockfile: missing"
    package_swift = ROOT / "Package.swift"
    if package_swift.exists():
        for number, line in enumerate(package_swift.read_text(encoding="utf-8").splitlines(), 1):
            code = line.split("//", 1)[0]
            if ".package(" in code and ("url:" in code or "http" in code):
                yield f"Package.swift:{number}: remote Swift package dependencies are not reviewed here"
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
