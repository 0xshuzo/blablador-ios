# Contributing to Blablador

Start with the [system map](docs/architecture/README.md). Pick the client you actually run. On a Mac,
`make run` starts SwiftUI and `cargo run --manifest-path desktop/Cargo.toml` starts egui. A change to one UI
does not automatically change the other.

## Start a change

Fork [surak/blablador-ios](https://github.com/surak/blablador-ios) if needed. With `origin` pointing to your
fork and `upstream` to the original repository, check your working tree and create a topic branch.

```sh
git status --short --branch
git fetch upstream main
git switch --no-track -c my-change upstream/main
```

Read the [component guide](AGENTS.md#before-editing) for each affected target. Compare the
[command map](docs/commands.md) with the [command path](docs/architecture/agent-engine.md) before assuming a missing command implies missing
functionality. When a behavior is implemented more than once, check the equivalent flows and explain any
intentional difference.

## Style and lint

Use an EditorConfig-aware editor. [The shared settings](.editorconfig) select four spaces for Swift,
Kotlin, Rust and Python, two for Markdown, JavaScript and YAML, and tabs for Make recipes.
Follow the existing layout around an edit, including [CLI rustfmt settings](cli/rustfmt.toml).
Avoid formatting unrelated files. Review both staged and unstaged diffs before committing.

Run from the root with Git, Make and Python 3.11+. No package install is needed.

```sh
make lint                         # staged and unstaged changes against HEAD
make lint LINT_BASE="$(git merge-base upstream/main HEAD)"  # include the branch
```

Stage new files first so Git can see them. The checks are read-only.

- Git flags whitespace errors in changed lines and tab indentation in Swift, Kotlin, Rust, Python
  and YAML. These checks do not enforce a line width or rewrite existing code.
- [The docs check](scripts/check-docs.py) checks ordinary inline links to local files and folders,
  fenced code blocks and the command map when present (`docs/commands.md`). It scans tracked Markdown even when
  the diff is empty. Preview anchors, external links and diagrams separately.
- If command registration moves, update the matching source pattern and inspect the dispatch path.
  The first column holds slash names. Only `Yes` and `via bla` count as the same spelling in an app column.
  Put alternate commands in backticks and split grouped rows when support diverges.
  A spelling check cannot verify behavior or permissions.

In the PR workflow, lint compares the merged tree with the first parent, the PR base.
Run the relevant component tests below in addition to lint.

## Building and testing

Run these commands from the repository root. Start with the row for your change. `make help` lists shortcuts
and `make check` reports tools for several platforms. You only need the tools for the targets you build.

| Target | Prerequisites | Build or run | Verify |
| --- | --- | --- | --- |
| Native Mac | Full Xcode with a macOS SDK supporting the SwiftUI APIs in the sources | `make build`, `make run` or `make xcode` | `swift test` and exercise the app |
| iPhone, iPad | Xcode and an installed simulator runtime | `make build-sim`, `make sim` | Exercise the changed flow in the simulator |
| [Android](android/README.md#building) | JDK 17, Android SDK 35, Gradle wrapper | `make apk` | `make test-android` |
| [bla](cli/README.md#building) | Stable Rust and Cargo, ALSA and D-Bus development headers and pkg-config on Linux | `cargo build --manifest-path cli/Cargo.toml` | `make test-cli` |
| [Rust desktop](desktop/README.md#building) | Stable Rust and [native libraries](desktop/README.md#building) | `cargo run --manifest-path desktop/Cargo.toml` | `make test-desktop` |
| Shared Rust [library](shared/AGENTS.md), `engine` and `vault` | Stable Rust and Cargo | `cargo check --manifest-path shared/Cargo.toml`, the same for `shared/engine` and `shared/vault` | `cargo test --manifest-path shared/Cargo.toml`, the same for `shared/engine` and `shared/vault`, and affected consumers |
| [Xbox](xbox/AGENTS.md) | Windows, nightly Rust and `rust-src` | Follow the [UWP build job](.github/workflows/xbox.yml) | Check package launch, controller and keyboard on the target |

### Apple builds

Open [Blablador.xcodeproj](Blablador/Blablador.xcodeproj) and choose **Blablador** with **My Mac** or a
simulator. Use the checked-in project. If adding a source file, check
[target membership](Blablador/AGENTS.md). Keep personal signing changes local. `make devices` lists available
destinations. `make phone DEVICE="My iPhone"` installs on a configured physical device.

For Apple source changes, run `make build-sim` before editing. Run `make sim` for shared UI changes and test
Mac-only behavior on Mac. `swift test` builds [BlabladorCore](Package.swift) without the app entry point. It
does not validate app launch, bundled executables, entitlements or the share extension. To focus a test, try
`swift test --filter SlashCommandTests`.

The Mac build can [embed Rust executables](docs/architecture/agent-engine.md#which-bla-runs). After a
Rust-only change, run `make build` explicitly before `make run`. The latter checks Apple source timestamps.
Confirm you launched the intended copy under `build/mac/Build/Products/Debug/`. Development builds can share
data with an installed app. Follow the [storage precautions](.agents/rules/data-integrity.md).

### Rust builds

The crates have separate manifests and lockfiles. To test CLI and desktop integration with sibling binaries,
run the following in one shell.

```sh
export CARGO_TARGET_DIR="$PWD/build/rust"
cargo build --locked --manifest-path cli/Cargo.toml
"$CARGO_TARGET_DIR/debug/bla" --help
cargo run --locked --manifest-path desktop/Cargo.toml
```

The GUI checks beside its executable for `bla` first. Rebuild the CLI after changing it. For CLI-only work the
first three commands suffice.

### What the checks cover

- [PR tests](.github/workflows/pr-tests.yml) run Swift unit tests on macOS, Android unit tests and a debug APK
  build, and the shared, CLI and desktop Rust suites on Linux. They also run on pushes to `main`.
  `make test-all` runs Swift, Android, CLI and desktop tests locally. Run the three shared Rust suites separately.
- Prefer fixtures and mock servers. Keep opt-in network checks separate. For example,
  `BLABLADOR_NETWORK_TESTS=1 swift test --filter PythonTests` loads the real Pyodide runtime. Ignored tests
  can call live services. Use isolated data and test credentials.
- For documentation changes, resolve relative links, preview Mermaid diagrams and verify build commands
  against the [Makefile](Makefile) and workflows. For agent guidance, check names, descriptions and discovery
  from the root and a component directory.

## Working with agents

Each component's `AGENTS.md` is the guide for that component; edit it directly. [Rules](.agents/rules) cover
changes spanning components. Follow the explicit links from the root guide even if your tool does not load
path-scoped rules.

| What changed? | Where to maintain it |
| --- | --- |
| A dependency or process boundary | [Architecture](docs/architecture/README.md) with its diagram and source links |
| A convention specific to one client | The component's `AGENTS.md` |
| Design, voice or copy for any client | [Style guide](docs/style-guide.md) |
| A constraint that spans clients | A focused [rule](.agents/rules) with appropriate `paths` and a link from the root guide |
| A repeated contributor task | One `.agents/skills/<name>/SKILL.md` with a single-line description |
| A skill offered to users in the app | [Product skills](shared/skills) and their [packaging instructions](shared/AGENTS.md) |

Use [build and test](.agents/skills/build-and-test/SKILL.md) to choose checks,
[cross-platform comparison](.agents/skills/cross-platform-check/SKILL.md) to trace equivalent behavior and
[PR review](.agents/skills/pr-review/SKILL.md) to check a branch. Project skills live in `.agents/skills`.

[The bla context plugin](cli/src/plugins/context.rs) walks from the project root to the working directory,
chooses one instruction file per level and clips each at 40 KiB. [Project skills](cli/src/plugins/skills.rs)
require a trusted project and are deduplicated by name. `bla "/skills"` lists what was found, and what was not
loaded and why.

If your checkout represents symlinks as plain files, open the canonical guides and skills directly. On Windows
check Git's `core.symlinks` setting and symlink support before cloning.

## Submitting a change

Review `git diff` and `git diff --cached` for unrelated edits, generated files and credentials. Describe the
user-visible change, affected clients and checks you ran, including any skipped platforms. For UI work,
include before and after screenshots where helpful. Open the PR from your topic branch against
`surak/blablador-ios:main`.

Keep READMEs about current use. Link deeper guides from the [documentation index](docs/README.md). Change the [architecture map](docs/architecture/README.md) when dependencies
or call paths move. Keep task-specific notes and test evidence in the PR or commit, durable regression
coverage in tests, and version history in [releases](https://github.com/surak/blablador-ios/releases). See the
[history and regression notes](docs/history.md) and the
[maintainer release checklist](docs/development/releases.md).
