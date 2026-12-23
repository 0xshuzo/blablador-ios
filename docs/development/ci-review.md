# Blablador code review in your repository

Blablador can review pull requests (GitHub) and merge requests (GitLab) with `bla`: the reviewer is Blablador's own model through `bla`, running with read-only tools. The reusable workflow and GitLab CI template live in [HelmholtzAI-FZJ/blablador-review](https://github.com/HelmholtzAI-FZJ/blablador-review); this repository's own pull requests use the copy in [.github/workflows/blablador-review.yml](../../.github/workflows/blablador-review.yml).

You need a Blablador API key (`BLABLADOR_API_KEY`). See [API access](https://surak.github.io/blablador-ios/model-shims.html) or ask for a key at the JSC token service.

## GitHub

The reusable workflow is [HelmholtzAI-FZJ/blablador-review](https://github.com/HelmholtzAI-FZJ/blablador-review/blob/main/.github/workflows/blablador-review.yml). Add a workflow to the repository to be reviewed:

```yaml
name: Blablador Code Review

on:
  pull_request:
    types: [opened, synchronize, ready_for_review, reopened]
  issue_comment:
    types: [created]

permissions:
  contents: read
  pull-requests: write
  issues: write

jobs:
  review:
    uses: HelmholtzAI-FZJ/blablador-review/.github/workflows/blablador-review.yml@4f2cac6138dcba3567f58dae019dbac900841ce7
    with:
      model: deepseek-v4.1-flash-at-hzdr
      bla_version: v4.2.0
      bla_repository: surak/blablador-ios
    secrets:
      BLABLADOR_API_KEY: ${{ secrets.BLABLADOR_API_KEY }}
```

Set `BLABLADOR_API_KEY` as a repository (or organization) secret. The called workflow runs automatically on non-draft pull requests from the same repository, and again when an OWNER, MEMBER or COLLABORATOR comments `/blablador-review` on a pull request. It installs a pinned, signed `bla` release from the repository given in `bla_repository`, reviews the pull request head with `model` (default `deepseek-v4.1-flash-at-hzdr`), and posts the review as a pull request comment. `model`, `bla_version` and `bla_repository` are optional `workflow_call` inputs with defaults (`deepseek-v4.1-flash-at-hzdr`, `v4.2.0`, `surak/blablador-ios`). Its read-only sandbox allows only `read`, `grep` and `glob`; shell, writes, network tools and reads outside the checkout are denied.

Pin the `uses:` reference **in your workflow** to a full commit SHA instead of `main` (or to a tag only if it is protected or immutable; ordinary tags can be moved). This is a security requirement, not just change control: the called workflow receives `BLABLADOR_API_KEY`, so a change or force-push to the ref it names would run arbitrary code with that secret in every consuming repository. This repository runs its local copy of the same workflow for its own pull requests, where the ruleset requires the `blablador-review` check.

## GitLab

Include the [GitLab template](https://github.com/HelmholtzAI-FZJ/blablador-review/blob/main/gitlab/blablador-review.yml) in `.gitlab-ci.yml`:

```yaml
include:
  - remote: https://raw.githubusercontent.com/HelmholtzAI-FZJ/blablador-review/4f2cac6138dcba3567f58dae019dbac900841ce7/gitlab/blablador-review.yml
```

Pin the raw URL to a full commit SHA too (or to an immutable/protected tag; ordinary tags can be moved). The template runs in your pipeline with `BLABLADOR_API_KEY` and `GITLAB_REVIEW_TOKEN` available, so pointing at mutable `main` or a movable tag lets any change to the upstream repository run code with those credentials in every consuming repository.

Add these masked CI/CD variables (protected off so merge-request pipelines receive them):

- `BLABLADOR_API_KEY` — the Blablador API key the review runs on.
- `GITLAB_REVIEW_TOKEN` — a project access token with role Reporter and scope `api`, used only to post the review note. Reporter cannot push, approve or merge.
- `BLA_REPOSITORY` — GitHub repository (`owner/name`) that publishes `bla` releases.

The job runs on non-draft merge-request pipelines, downloads and verifies the pinned, signed `bla` release from `BLA_REPOSITORY` itself (so the runner does not need `bla` installed, though the Debian-based image needs `git`, `curl`, `openssl` and `python3`, which the template installs), reviews the merge request head, and posts one note on the merge request. If your runners need a tag, image or another model, override the job in your `.gitlab-ci.yml`:

```yaml
blablador-review:
  tags: [public-docker]
  variables:
    BLA_MODEL: alias-large
```

## What the reviewer can see

Both integrations copy the pull request/merge request head as raw blobs, drop instruction files (`AGENTS.md`, `CLAUDE.md`, `.claude`, `.bla`, `.agents`, `.mcp.json`), symlinks and ignore/attribute files, and give `bla` only `read`, `grep` and `glob` tools inside the copy. This repository's own workflow also leaves out its vendored preview libraries. The diff and description are passed as untrusted data. The reviewer never receives the GitLab token; in GitHub it runs without the repository token.

The review is a comment, not a required check in other repositories. In this repository, the `main` ruleset requires the `blablador-review` check. The release key that signs `SHA256SUMS.txt` is pinned in this repository's workflow, `docs/install.sh`, `cli/src/update.rs` and `.github/workflows/apt.yml`, and in the reusable templates in [HelmholtzAI-FZJ/blablador-review](https://github.com/HelmholtzAI-FZJ/blablador-review). `scripts/sign-release.sh` checks those local pins and also fetches and checks the two external files (`.github/workflows/blablador-review.yml` and `gitlab/blablador-review.yml`); update all of them when rotating the key (see [Releases](releases.md)).
