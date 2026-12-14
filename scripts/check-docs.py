"""Check repository-relative Markdown links and the static command tables, without running a client."""

from pathlib import Path
import posixpath
import re
import subprocess
import sys
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
MAP = "docs/commands.md"
APPS = ("Mac", "Desktop", "iOS", "Android")


def read(path):
    return (ROOT / path).read_text(encoding="utf-8")


def section(source, start, end):
    _, found, rest = source.partition(start)
    body, closed, _ = rest.partition(end)
    if not found or not closed:
        sys.exit(f"Cannot locate {start!r} through {end!r}. Check the registry patterns in {__file__}.")
    return body


def registries():
    # Keep these patterns next to one another. Only match the literal registrations in each client.
    main = read("cli/src/main.rs")
    # /steer comes from help and the TUI. /system only appears in dispatch. Take the first
    # name of each top-level match arm to avoid counting aliases or nested argument matches.
    help_text = section(main, 'const CHAT_HELP: &str = "', '";')
    cli = set(re.findall(r"^/([\w-]+)", help_text, re.M))
    dispatch = section(main, "match name {", "_ => match agent.command")
    indent = re.match(r'\s*\n( +)"', dispatch)
    if not indent:
        sys.exit("Cannot identify the top-level CLI command arms in cli/src/main.rs")
    cli.update(re.findall(r'^' + indent[1] + r'"([\w-]+)"', dispatch, re.M))
    for plugin in (ROOT / "cli/src/plugins").glob("*.rs"):
        cli.update(re.findall(r'CommandSpec\s*\{\s*name:\s*"([\w-]+)"', read(plugin)))

    swift = section(read("Blablador/Blablador/Goals.swift"), "static let all: [SlashCommand]", "return all")
    apple = re.compile(r'(?:SlashCommand\(\s*name:\s*|(?:panel|toggle|mode)\(\s*)"([\w-]+)"')
    ios = re.sub(r"#if os\(macOS\).*?#endif", "", swift, flags=re.S)
    kotlin = read("android/app/src/main/java/de/fz_juelich/blablador/ui/SlashCommands.kt")
    desktop = section(read("desktop/src/commands.rs"), "pub const TABLE:", "];")
    return {
        "Terminal": cli,
        "Mac": set(apple.findall(swift)),
        "Desktop": set(re.findall(r'^\s*\("([\w-]+)"', desktop, re.M)),
        "iOS": set(apple.findall(ios)),
        "Android": set(re.findall(r'SlashCommand\(\s*"([\w-]+)"', kotlin)),
    }


def check_commands():
    actual = registries()
    listed = {key: set() for key in actual}
    seen = set()
    table = None
    for number, line in enumerate(read(MAP).splitlines(), 1):
        if not line.startswith("|"):
            table = None
            continue
        row = [cell.strip() for cell in line.strip("|").split("|")]
        if row[0] in ("Terminal", "App command"):
            table = row[0]
            if tuple(row[1:-1]) != APPS:
                yield f"{MAP}:{number}: expected columns {APPS}"
            continue
        if not table or row[0].lstrip(":").startswith("---"):
            continue
        names = re.findall(r"`/([\w-]+)`", row[0])
        if len(row) != 6 or not names or len(set(names)) != len(names) or seen.intersection(names):
            yield f"{MAP}:{number}: malformed or duplicate row for {row[0]}"
            continue
        seen.update(names)
        if table == "Terminal":
            listed["Terminal"].update(names)
        elif not any(cell in ("Yes", "via bla") for cell in row[1:-1]):
            yield f"{MAP}:{number}: no app registers {row[0]}"
        for app, cell in zip(APPS, row[1:-1]):
            if cell in ("Yes", "via bla"):
                listed[app].update(names)
            for alias in re.findall(r"`/([\w-]+)`", cell):
                if alias not in actual[app]:
                    yield f"{MAP}:{number}: {app} has no /{alias} alternative"

    for client, commands in actual.items():
        for name in sorted(commands - listed[client]):
            yield f"{MAP}: {client} registers /{name} but the map omits it"
        for name in sorted(listed[client] - commands):
            yield f"{MAP}: /{name} is listed for {client} but absent from its registry"


def check_links():
    # Check the case-sensitive Git paths even on case-insensitive Macs. Include directory links.
    tracked = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT).decode().split("\0")
    targets = set(tracked)
    for name in tracked:
        targets.update(p.as_posix() for p in Path(name).parents)
    for name in tracked:
        if not name.endswith(".md") or (ROOT / name).is_symlink() or not (ROOT / name).is_file():
            continue
        fence = None
        for number, line in enumerate(read(name).splitlines(), 1):
            marker = re.match(r"^\s*(`{3,}|~{3,})", line)
            if marker and not fence:
                fence = marker[1]
                continue
            if fence:
                if line.strip().startswith(fence) and not line.strip().strip(fence[0]):
                    fence = None
                continue
            # Ordinary inline links and images. Ignore URLs, fragments and examples in code spans.
            for link in re.findall(r"\]\(([^()\s]+)\)", re.sub(r"`[^`]*`", "", line)):
                url = urlsplit(link)
                if url.scheme or url.netloc or not url.path:
                    continue
                path = posixpath.normpath(posixpath.join(posixpath.dirname(name), unquote(url.path)))
                if path not in targets or not (ROOT / path).exists():
                    yield f"{name}:{number}: missing local link target {link}"
        if fence:
            yield f"{name}: unclosed {fence} code fence"


if __name__ == "__main__":
    errors = list(check_links())
    if (ROOT / MAP).is_file():
        errors.extend(check_commands())
    if errors:
        sys.exit("\n".join(errors))
    print("Documentation checks passed.")
