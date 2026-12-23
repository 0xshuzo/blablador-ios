---
name: cross-platform-check
description: Trace a Blablador feature across clients to find differences in behavior, ownership or command support before implementing or reviewing a change.
---

# Compare one behavior

Start with a user action and expected result, for example changing thinking effort on the selected model. Use
`docs/architecture/README.md` and `.agents/rules/cross-platform.md` from the repository root.

1. For command changes, first find the row in `docs/commands.md`. Locate the visible entry points in each
   relevant client. Search menu labels, slash names, aliases and settings. A missing slash command can coexist with a working picker.
2. Trace the action through parsing, state mutation, persistence and the outgoing request. Distinguish an
   independent implementation from a shared library call or a `bla` subprocess. For JSON events check both
   producers and readers.
3. Compare supported platforms, defaults, unsupported inputs, cancellation and restore behavior. Verify
   differences in source or tests. Mark unknowns and deliberate platform limits separately.
4. Return a short table with client, source path or symbol, observed behavior, difference and corresponding
   test. Identify changes needed for parity and any user decision about scope. A comparison request by itself
   calls for a report.
5. If implementing the change, update the affected tests and any diagram whose dependency or process boundary changed.
