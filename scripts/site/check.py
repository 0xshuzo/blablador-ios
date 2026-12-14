"""Verify the Pages tree with a local browser and deterministic release responses."""

import argparse
from pathlib import Path
from urllib.parse import unquote, urljoin, urlsplit

import html5lib
from playwright.sync_api import sync_playwright

# Serve at a project prefix to catch accidental links to the host root.
SITE = "https://preview.invalid/blablador-ios/"
RELEASES = "https://github.com/surak/blablador-ios/releases/latest"
API = "https://api.github.com/repos/surak/blablador-ios/releases/latest"
DOWNLOADS = {
    "-android.apk": "Blablador-1.0-android.apk",
    "-linux-x86_64.tar.gz": "Blablador-1.0-linux-x86_64.tar.gz",
    "-linux-arm64.tar.gz": "Blablador-1.0-linux-arm64.tar.gz",
    "-windows-setup.exe": "Blablador-windows-setup.exe",
    "-windows-arm64-setup.exe": "Blablador-windows-arm64-setup.exe",
}


def check_html(root):
    pages = {}
    targets = []
    for path in sorted(root.rglob("*.html")):
        name = path.relative_to(root).as_posix()
        parser = html5lib.HTMLParser(namespaceHTMLElements=False)
        doc = parser.parse(path.read_text(encoding="utf-8"))
        if parser.errors:
            raise ValueError(f"{name}: {parser.errors}")
        ids = set()
        for element in doc.iter():
            anchor = element.get("id")
            if anchor:
                if anchor in ids:
                    raise ValueError(f"{name}: duplicate id {anchor}")
                ids.add(anchor)
            for attr in ("href", "src", "poster"):
                value = element.get(attr)
                if value is not None and not urlsplit(value).netloc and not urlsplit(value).scheme:
                    targets.append((name, value))
        pages[name] = ids

    for page, value in targets:
        url = urljoin(SITE + page, value)
        if not value or not url.startswith(SITE):
            raise ValueError(f"{page}: invalid project link {value!r}")
        target = urlsplit(url[len(SITE):])
        name = unquote(target.path)
        if not name or name.endswith("/"):
            name += "index.html"
        if not (root / name).is_file():
            raise ValueError(f"{page}: missing {value}")
        if target.fragment and name in pages and unquote(target.fragment) not in pages[name]:
            raise ValueError(f"{page}: broken fragment {value}")
    print(f"Checked {len(pages)} pages and {len(targets)} local references")
    return pages


def check_browser(root, pages):
    # The CLI tarballs have the same suffixes as the GUI. Put them first, as in a real release.
    files = ["Blablador-1.0-bla-linux-arm64.tar.gz", "Blablador-1.0-bla-linux-x86_64.tar.gz",
             *DOWNLOADS.values()]
    release = {"tag_name": "v1.0", "assets": [
        {"name": name, "browser_download_url": "https://downloads.invalid/" + name} for name in files
    ]}
    errors = []

    def serve(route):
        url = route.request.url
        if url == API:
            return route.fulfill(json=release, headers={"Access-Control-Allow-Origin": "*"})
        if url.startswith(SITE):
            path = (root / unquote(urlsplit(url[len(SITE):]).path)).resolve()
            if root in path.parents and path.is_file():
                return route.fulfill(path=path)
        errors.append(f"Unexpected request: {url}")
        route.abort()

    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel="chrome")
        page = browser.new_page(service_workers="block")
        page.set_default_timeout(5000)
        page.route("**/*", serve)
        page.on("pageerror", lambda error: errors.append(str(error)))
        for width, scheme in [(390, "dark"), (1200, "light")]:
            page.set_viewport_size({"width": width, "height": 850})
            page.emulate_media(color_scheme=scheme)
            for name in pages:
                page.goto(SITE + name, wait_until="networkidle")
                if page.evaluate("document.documentElement.scrollWidth > window.innerWidth"):
                    errors.append(f"{name}: horizontal overflow at {width}px")
                if name == "index.html":
                    for suffix, filename in DOWNLOADS.items():
                        links = page.locator(f'[data-asset="{suffix}"]')
                        expected = "https://downloads.invalid/" + filename
                        if not links.count() or any(a.get_attribute("href") != expected for a in links.all()):
                            errors.append(f"Incorrect release link for {suffix}")

        page.route(API, lambda route: route.fulfill(status=503, headers={"Access-Control-Allow-Origin": "*"}))
        page.goto(SITE + "index.html", wait_until="networkidle")
        for a in page.locator("[data-asset]").all():
            suffix = a.get_attribute("data-asset")
            if suffix not in DOWNLOADS or a.get_attribute("href") not in (
                RELEASES, RELEASES + "/download/" + DOWNLOADS[suffix]
            ):
                errors.append(f"Invalid fallback for {suffix}")
        browser.close()
    if errors:
        raise SystemExit("\n".join(errors))
    print("Desktop and mobile layouts, release links and API fallback passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("site", type=Path, help="directory containing index.html")
    root = parser.parse_args().site.resolve()
    check_browser(root, check_html(root))
