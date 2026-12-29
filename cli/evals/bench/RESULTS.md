# Bench results

[How these are made](README.md#results-over-time). One line per full run of the [33 tasks](tasks), added by `run.py --log`. The
score counts every try. Requests, tokens and seconds are averages per try. The Lean task (12) is left out where Lean is not
installed.

| Date | bla | Commit | Model | Passed | Tries | Requests | Tokens in | Tokens out | Seconds |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 2026-12-29 | 4.2.5 | `0eb0541` | `deepseek-v4.1-flash-at-hzdr` | 97/99 | 3 | 5.1 | 42,192 | 784 | 11 |
