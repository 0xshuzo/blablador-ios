# Security policy

Blablador talks to the research LLM gateway at Forschungszentrum Jülich and stores API keys and chats on your
own devices. If you find a security problem, please report it privately rather than in a public issue.

## Reporting a vulnerability

Use GitHub's private vulnerability reporting:
<https://github.com/surak/blablador-ios/security/advisories/new>

Or email the maintainer, Alexandre Strube, at the address in the [commits](https://github.com/surak/blablador-ios/commits/main)
of this repository.

Please include what you found, the platform and version (it is shown in the about screen and in `bla --version`),
and the steps to reproduce it. You will hear back within a week; please give time for a fix before disclosing.

## Supported versions

Only the newest release of each app receives fixes. Update through the app, the store, or the downloads on
<https://surak.github.io/blablador-ios/>.

## What is in scope

- The apps under `Blablador/` (Apple), `android/`, `desktop/`, `cli/` (`bla`), `xbox/` and `shared/`.
- How API keys, chats and files are stored and sent, and the install and update scripts in `docs/` and `scripts/`.

## What is not in scope

- The Blablador service itself; report those to the operators at Forschungszentrum Jülich.
- Problems that need an attacker who already controls your machine or your API key.

## Supply chain

Dependency and secret checks run in CI and can be run locally:

- `python3 scripts/check-supply-chain.py` (also part of `make lint`) verifies that workflow actions are pinned to
  full commit SHAs, every `cargo` command in a workflow passes `--locked` (except the Xbox UWP build with `-Z build-std`, whose
  standard-library crates are not in its lockfile), every `Cargo.toml` has a committed `Cargo.lock` and no wildcard
  or git dependencies (including `[patch]`/`[replace]` tables), the Android Gradle lockfile exists, `Package.swift`
  has no remote packages and the web asset licenses are present. The script needs Python 3.11+ for `tomllib`; on
  older Python it falls back to a lighter wildcard/git scan.
- `.github/workflows/security.yml` runs gitleaks (pinned release, checksum verified) over the full git history and
  the tracked tree; reviewed false positives live in `.gitleaks.toml`.
- `.github/workflows/dependencies.yml` runs osv-scanner over every lockfile; reviewed unmaintained notices and
  pinned-version advisories live in `.github/osv-scanner.toml`.
