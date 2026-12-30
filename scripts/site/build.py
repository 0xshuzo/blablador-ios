"""Assemble the static Pages tree and render CLI Markdown, preserving project-relative URLs."""

from html import escape
from pathlib import Path
import posixpath
import re
import shutil
import subprocess
import tempfile
from urllib.parse import unquote, urlsplit

from markdown_it import MarkdownIt

ROOT = Path(__file__).resolve().parents[2]
OUTPUT = ROOT / "build/site"
GITHUB = "https://github.com/surak/blablador-ios"
MARKDOWN = MarkdownIt("commonmark", {"html": False}).enable("table")


def relative(target, current):
    return posixpath.relpath(target, posixpath.dirname(current) or ".")


def rewrite(href, source, pages):
    url = urlsplit(href)
    if url.scheme or url.netloc or not url.path:
        return href
    path = posixpath.normpath(posixpath.join(posixpath.dirname(source), unquote(url.path)))
    if path in pages:
        target = relative(pages[path], pages[source])
    elif (ROOT / path).exists():
        kind = "tree" if (ROOT / path).is_dir() else "blob"
        target = f"{GITHUB}/{kind}/main/{path}"
    else:
        raise ValueError(f"{source}: missing link target {href}")
    return target + href[len(url.path):]


def render(source, pages, output):
    current = pages[source]
    tokens = MARKDOWN.parse((ROOT / source).read_text(encoding="utf-8"))
    sections = []
    ids = set()
    for i, token in enumerate(tokens):
        if token.type == "heading_open":
            title = tokens[i + 1].content
            slug = re.sub(r"[^\w -]", "", title.lower()).replace(" ", "-")
            anchor = slug
            suffix = 0
            while anchor in ids:
                suffix += 1
                anchor = f"{slug}-{suffix}"
            ids.add(anchor)
            token.attrSet("id", anchor)
            if token.tag == "h2":
                sections.append(f'<a href="#{anchor}">{escape(title)}</a>')
        for child in token.children or []:
            if child.type == "link_open":
                child.attrSet("href", rewrite(child.attrGet("href"), source, pages))

    def nav(href, title):
        return f'<a href="{escape(relative(href, current))}">{escape(title)}</a>'

    home = nav("index.html", "Blablador")
    menu = [nav("cli/index.html", "CLI"), nav("cli/plugins-api.html", "Plugin API")]
    if "docs/commands.md" in pages:
        menu.append(nav("commands.html", "Commands"))
    if (output / "style-guide.html").exists():
        menu.append(nav("style-guide.html", "Style guide"))
    if (output / "guide.html").exists():
        menu.append(nav("guide.html", "Guides"))
    body = MARKDOWN.renderer.render(tokens, MARKDOWN.options, {})
    page = output / current
    page.parent.mkdir(parents=True, exist_ok=True)
    page.write_text(f"""<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>{escape(tokens[1].content)} · Blablador</title>
  <link rel="icon" href="{relative('logo.svg', current)}">
  <link rel="stylesheet" href="{relative('assets/horizon.css', current)}">
  <link rel="stylesheet" href="{relative('assets/reference.css', current)}">
</head>
<body>
  <header>{home}<nav aria-label="Reference">{' '.join(menu)}</nav></header>
  <div class="layout">
    <aside><nav aria-label="On this page">{' '.join(sections)}</nav></aside>
    <main>{body}</main>
  </div>
</body>
</html>
""", encoding="utf-8")


def build(output):
    # Only publish tracked files. Never pick up scratch files from a local preview.
    tracked = subprocess.check_output(["git", "ls-files", "-z"], cwd=ROOT).decode().split("\0")
    pages = {"cli/README.md": "cli/index.html", "cli/PLUGINS.md": "cli/plugins-api.html"}
    for path in tracked:
        if path.startswith("docs/"):
            src = ROOT / path
            if src.is_symlink():
                raise ValueError(f"Refusing to publish symlink {path}")
            dest = output / path[len("docs/"):]
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(src, dest)
        if path.startswith("cli/docs/") and path.endswith(".md"):
            pages[path] = "cli/" + path[len("cli/docs/"):-3] + ".html"
    if "docs/commands.md" in tracked:
        pages["docs/commands.md"] = "commands.html"

    for source, target in pages.items():
        if (output / target).exists():
            raise ValueError(f"{source}: duplicate output {target}")
        render(source, pages, output)

    # Keep the existing GitHub links working when the site is served directly from docs/.
    for name in ("index.html", "guide.html"):
        path = output / name
        if not path.exists():
            continue
        html = path.read_text(encoding="utf-8")
        for source, target in pages.items():
            html = html.replace(f'href="{GITHUB}/blob/main/{source}"', f'href="{target}"')
        html = html.replace(f'href="{GITHUB}/tree/main/cli"', 'href="cli/index.html"')
        if name == "guide.html":
            html = html.replace("CLI reference on GitHub", "CLI reference")
        if name == "index.html":
            html = html.replace("</nav>", '<a href="cli/index.html">CLI reference</a></nav>', 1)
        path.write_text(html, encoding="utf-8")
    print(f"Rendered {len(pages)} reference pages in {OUTPUT}")


if __name__ == "__main__":
    OUTPUT.parent.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=OUTPUT.parent) as tmp:
        stage = Path(tmp) / "site"
        build(stage)
        if OUTPUT.exists():
            if OUTPUT.is_symlink() or not (OUTPUT / "cli/index.html").is_file():
                raise SystemExit(f"Move the existing {OUTPUT} aside before building.")
            OUTPUT.rename(Path(tmp) / "previous")
        stage.rename(OUTPUT)
