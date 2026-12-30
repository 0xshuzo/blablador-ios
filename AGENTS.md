# Working on Blablador

Blablador has several clients for the same service. Start with the [system map](docs/architecture/README.md)
if a change crosses processes or platforms. The native Mac app and Rust desktop app both run on macOS. Find
out which one the user is running.

## Before editing

Check the working tree and preserve unrelated edits. Read the guide for each affected component, even when
starting at the repository root. Paths in this table are relative to the root.

| Change | Guide |
| --- | --- |
| SwiftUI, share extension, Swift tests | [Apple](Blablador/AGENTS.md) |
| Compose and Android services | [Android](android/AGENTS.md) |
| Terminal agent, plugins, JSON interface | [bla](cli/AGENTS.md) |
| Windows, Linux, Raspberry Pi or Rust GUI on Mac | [Desktop](desktop/AGENTS.md) |
| Rust library, model catalog, built-in product skills | [Shared](shared/AGENTS.md) |
| UWP app on Xbox | [Xbox](xbox/AGENTS.md) |

- Follow the [cross-platform rules](.agents/rules/cross-platform.md) for user-visible behavior and shared
  protocols. User-visible design and copy follow the [style guide](docs/style-guide.md): black-and-white
  logo, Horizon colours and type, and the Blablador voice. Check the [command map](docs/commands.md) for UI
  equivalents and differences in behavior.
- Read the [data rules](.agents/rules/data-integrity.md) before touching credentials, persistence, history,
  tools or permissions. Never hardcode keys or run tests against user data.
- For release work, follow the [release checklist](docs/development/releases.md). Keep publishing separate
  from ordinary development.

## Verify the change

Run [`make lint`](CONTRIBUTING.md#style-and-lint) and the [checks for affected targets](CONTRIBUTING.md#building-and-testing).
Reproduce the behavior, exercise the change and check an adjacent failure case. For Apple source changes,
run `make build-sim` before editing and `make sim` for shared UI changes. Review the diff and report what
ran, what failed and what remains unverified.

Use the [contributor skills](.agents/skills) for test selection, cross-platform comparisons or PR review. The
apps ship a separate set in [shared/skills](shared/skills).

## Keep the map current

When a component, dependency or process boundary changes, update the relevant
[architecture diagram and source links](docs/architecture/README.md) in the same change. Put enduring
constraints in the narrowest applicable guide. Keep release history in
[release notes](https://github.com/surak/blablador-ios/releases) and task evidence in the commit or PR. Edit
`AGENTS.md` files directly.
