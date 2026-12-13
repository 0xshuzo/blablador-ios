---
name: pr-review
description: Review a Blablador branch or pull request for regressions in client behavior, storage, release compatibility and test coverage.
---

# Review a contribution

Establish the intended behavior, actual base and changed files. For a branch review use the merge base with
the target branch. Include uncommitted changes when reviewing the working tree.

- Read the affected component guides. Follow the changed path from input to its observable result. A GUI
  command, a CLI plugin and a remote model tool can have similar names and different owners.
- Check any touched boundaries in `docs/architecture/README.md`. For shared behavior compare clients. For
  `bla --json` inspect every affected decoder and resume path. For storage or permissions use
  `.claude/rules/data-integrity.md`.
- For releases check asset names, version sources and checksum consumers against
  `docs/development/releases.md`. For documentation verify source references, links, diagrams, scoped
  instructions and skill aliases.
- Compare tests with the likely regression. Identify the smallest reproducer and run relevant local checks
  where possible. Record skipped targets.
- Present actionable findings in severity order with file, location, triggering conditions and impact.
  Separate questions and test gaps from confirmed defects. If no actionable issues remain, say so. Return the
  review locally unless posting was requested.
