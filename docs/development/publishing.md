# Generating a Pages site with the CLI reference

The [generator](../../scripts/site/build.py) stages the tracked contents of `docs/` under
`build/site/`, preserving the HTML pages, installer URLs and media. It renders [the CLI README](../../cli/README.md)
and [plugin protocol](../../cli/PLUGINS.md) and discovers topic guides under `cli/docs/` and the
command map at `docs/commands.md` when present. Keep the Markdown as the source. Never commit generated HTML.

## Preview

From the repository root with Python 3.12 and Make, run the following.

```sh
python3 -m venv build/docs-env
. build/docs-env/bin/activate
python -m pip install -r scripts/site/build-requirements.txt
make docs-serve
```

Open [the local home page](http://127.0.0.1:8000/) and follow **CLI reference**. Stop with Ctrl-C.
`make docs` builds without serving. Run it again after edits. Add new guides to Git before previewing.
Keep `build/site/` for generated output only. Each successful build replaces it.

The renderer preserves relative links among the published guides. Links to other repository files go to
GitHub. The public homepage gets a CLI reference link in the generated copy. Existing Markdown links on the
web guide point at their HTML equivalents there. The static source continues to work without a build.

## Optional deployment for maintainers

The [Build documentation workflow](../../.github/workflows/reference.yml) builds on relevant PRs and
main-branch changes. It can also be started manually. Publishing is off by default. PRs cannot deploy.

1. Merge the website checks first. The build looks for `scripts/site/check.py` and runs it against the
   generated tree. Without that check the workflow does not upload a Pages artifact.
2. Run **Build documentation** on `main` and review the build and website check results before switching.
3. In **Settings → Pages**, [select GitHub Actions as the publishing source](https://docs.github.com/en/pages/getting-started-with-github-pages/configuring-a-publishing-source-for-your-github-pages-site).
   Set the repository Actions variable `PUBLISH_GENERATED_DOCS` to `true`.
4. Dispatch **Build documentation** on `main`. Check the deployment URL, CLI reference, existing API
   page and installer links. Subsequent relevant pushes to `main` rebuild and deploy.

To return to the static site, unset the variable and restore the original branch and `/docs` publishing
source. Only the deployment job requests Pages write and OIDC permissions.
