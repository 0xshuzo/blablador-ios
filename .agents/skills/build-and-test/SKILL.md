---
name: build-and-test
description: Choose and run Blablador checks for a change, including the distinction between Swift package tests, app builds and Rust consumers.
---

# Verify a Blablador change

1. Inspect the diff, including staged and new files. Identify the affected rows in `CONTRIBUTING.md` from the
   repository root. Read each component's `AGENTS.md`. For a documentation-only diff, use the documentation
   checks there. Run `make lint` for tracked edits. Include the branch with `LINT_BASE` when appropriate.
2. Select a test that exercises the changed behavior. Verify prerequisites for that target. For Apple source
   work, include the simulator baseline and distinguish `BlabladorCore` tests from compiling the app entry
   point and extension.
3. For `shared/src`, `shared/engine` and `shared/vault` changes, test that crate itself plus its affected consumers. For `shared/skills`, check
   the Swift copy, Android asset link and CLI inclusion. A green `make test-all` alone misses the shared
   crates' own tests.
4. Use temporary data and fake services. Keep opt-in live tests, installers and publishing out of routine
   checks. If a target is unavailable, run independent checks and report the gap.
5. For app-to-CLI changes, verify which executable actually runs. A passing CLI test does not refresh
   `Contents/Resources/bla`. Build the Mac target explicitly or place the intended local binary beside the
   Rust GUI. See `docs/architecture/agent-engine.md`.
6. Report commands, targets, outcomes and remaining coverage. Distinguish a build, a launch and an interaction test.
