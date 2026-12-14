# Checking the Blablador site

The [website workflow](../../.github/workflows/website.yml) runs for changes to the site, checker or
workflow. Run the same check at the repository root with Python 3.12 and Chrome installed.

```sh
python3 -m venv build/site-check
build/site-check/bin/python -m pip install -r scripts/site/check-requirements.txt
build/site-check/bin/python scripts/site/check.py docs
```

Pass a different directory in place of `docs` to check a generated Pages tree. The check parses HTML,
looks for duplicate IDs and invalid local references, and loads each page in headless Chrome at phone
and desktop widths. The synthetic origin includes the project's URL prefix.

Chrome gets local files and a fixed release response. The fixture puts CLI archives before desktop
archives with the same suffix and exercises the fallback links when GitHub is unavailable.
No files are downloaded from a release or installed by the test. Review external links separately.

These checks run with read-only repository access. They do not retry failed deployments or change the Pages
source. A maintainer can require the check for merges through the repository's branch protection settings.
