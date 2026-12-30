# Eval tasks

[Back to bla](../README.md)

Two sets of tasks, both scored by a program and not by what the model says about its work:

| To measure… | Use |
| --- | --- |
| A change to prompts, tools or the agent loop, with one agent | [bench/](bench/README.md): 33 coding and science tasks, a pass-rate table, a comparison of two binaries and [results over time](bench/RESULTS.md) |
| One agent against a team, or a Lean proof | The runner on this page, [run.py](run.py) |

## Tasks

| task | what it asks | how it is scored |
| --- | --- | --- |
| `code` | implement `textstats.py` from [TASK.md](code/TASK.md) | the tests in `code/hidden_test.py`, which the agents never see |
| `docs` | find the five defaults [`plant.py`](docs/plant.py) made false in a copy of `configuration.md` | how many of the planted settings the answer names |
| `proof:NAME` | prove or disprove a [problem](proof/problems.json) in Lean | the runner compiles each proof file the agents wrote against the problem's own statement (`example : STATEMENT := NAME`), with no sorry and only the standard axioms: bla gives no verdict, and the model's word is not a score |

Each task runs in one or more **arms**, which the last part of its name picks:

| arm | what runs |
| --- | --- |
| `solo` | one agent, with the task as its message, or `/proof` |
| `team` | `/swarm TASK`: the main agent starts a [team](../docs/plugins.md), unless it judges that the task does not split |
| `oldswarm` | `/swarm` of an older bla from before teams had a plan, given with `--baseline` |

## Run

From the repository root, with a [built bla](../../CONTRIBUTING.md#rust-builds):

```sh
python3 cli/evals/run.py --bla build/rust/debug/bla code:solo code:team docs:solo docs:team
python3 cli/evals/run.py --bla build/rust/debug/bla proof:imo_1964_p2:solo proof:imo_1964_p2:team
python3 cli/evals/run.py --bla NEW --baseline OLD code:oldswarm
```

Runs go one after another, each for at most 45 minutes. A run's folder, with the agents' files and `answer.txt`, is in
`eval-runs/NAME-ARM/`, and starting it again replaces it. Each result is a line in `eval-runs/results.jsonl`: seconds,
requests, tokens and the score. `--out FOLDER` puts them elsewhere.

Every run spends requests on Blablador with your key, which is a shared service: run what you need. Each run gets its
own `BLA_HOME` and memory, so your sessions, settings and facts are untouched. One run of each is a smoke test, not a benchmark: the same
task on the same model can go either way.

The proof tasks need Lean and Mathlib first (`/lean setup FOLDER`, or the proof recipe offers it). The runner looks for
them in `~/.bla/proof`. After `/lean setup FOLDER`, give `--proof-home FOLDER/bla-proof`. It only reads that Mathlib
project. Without them a proof is written but
not checked, and counts as `open`.

## Proof problems

Each problem in [problems.json](proof/problems.json) has a `level` and the `models` to run it with:

| level | problems | models | why |
| --- | --- | --- | --- |
| floor | `imo_1964_p2`, `imo_1982_p1` | any | they show the harness works |
| small | `imo_1977_p6`, `imo_1968_p5_1`, `putnam_1971_a1` | small (Qwen3.8 27B, Qwen 4 35B) | strong models such as DeepSeek V4.1 solve IMO problems alone, so these test whether agents help a small model |
| hard | `erdos_741_ii` | strong | Erdős #741 (ii), solved only in 2026 |
| stretch | `erdos_125` | strong | Erdős #125, which Codex (GPT-5.5) failed within 12 hours |

A problem's statement is read when the run starts. The source is a URL (miniF2F, PutnamBench) or a file in
[statements/](proof/statements) for a port. The agent gets the `open`s and definitions before the theorem, then
the theorem without its proof. `reference` holds the address of a published proof, and the runner never gives it to
an agent. Proof runs turn the `web` plugin off in the run's own settings, so no agent can look the solution up (one
did, for an IMO problem); one could still read this repository, so run with `--out` outside the checkout. Each result lists every proof file checked (`checked`, each with its verdict and why) and the run's
`verdict`. A proof counts only for the problem as given: its definitions come first, word for word, and the kernel
checks `example : STATEMENT := NAME` against the theorem the agent proved, so a proof of an easier statement does not
compile there.

The two Erdős problems are ports of statements in Google DeepMind's
[formal-conjectures](https://github.com/google-deepmind/formal-conjectures) to plain Mathlib. Each file's header
gives the source commit, the licence, what was changed and why, and maps Erdős's words to the Lean, noting where the
Lean is stronger or weaker than his words. A person still has to sign off on that check (`faithfulness`).
`expect` is the known answer. The agent is given the bare proposition and must decide whether to prove it or its
negation. `original` says whether the statement is the problem's own question and not a variant.

- `erdos_741_ii` is expected to be true. The basis condition in the Lean is stronger than erdosproblems.com's
  definition: every number, not every large enough one.
- `erdos_125` asks whether A + B has positive lower density, as erdosproblems.com does. It is expected to be
  false. formal-conjectures also states the first source's question read literally, as whether the density
  exists and is positive. Disproving that proves less, and arXiv 2605.22763 calls it a misformalization.

AlphaProof Nexus solved both (arXiv 2605.22763), and its Lean proofs have been public since May 2026. A model
trained after that may have seen them, so a solve is weaker evidence than it looks. Those proofs were checked with
Lean and Mathlib v4.27.0. When they were added, the ports compiled with `sorry` against v4.37.0, with no names changed.
`/lean setup` installs the Mathlib of the day, so compile them again before a run. The published proofs were not
compiled here.

No results are claimed for any of these problems yet. To check every statement without a model, compile it from a
Mathlib project (`lake env lean FILE`). The ports carry their own checks, and [checks.lean](proof/checks.lean) shows
that the other new problems' hypotheses can hold.
