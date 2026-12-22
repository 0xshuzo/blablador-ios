#!/usr/bin/env python3
"""Checks the graders without a model: each must fail on its untouched fixture and pass once the task's reference
solution is copied over it. Runs in `cargo test` (tests/evals.rs) and needs only Python's standard library."""
import os, shutil, subprocess, sys, tempfile

sys.dont_write_bytecode = True

HERE = os.path.dirname(os.path.abspath(__file__))
SKIP = 77


def grade(task, work):
    try:
        r = subprocess.run([sys.executable, "-I", os.path.join(task, "grade.py"), work], capture_output=True, text=True, timeout=300)
        return r.returncode, (r.stdout + r.stderr).strip()
    except (subprocess.TimeoutExpired, OSError) as e:
        return None, str(e)


def check_runner(bad):
    """The runner's own rules: only 0/1/77 are verdicts, and a grader that failed is ungraded, never a fail."""
    sys.path.insert(0, HERE)
    import run as bench
    for code, want in ((0, "pass"), (1, "fail"), (77, "skip"), (2, "error"), (None, "error")):
        if bench.verdict_of(code) != want:
            bad.append(f"run.py: verdict_of({code}) is {bench.verdict_of(code)}, not {want}")
    if bench.tally(["pass", "fail", "skip", "error"]) != (1, 2, 1, 1):
        bad.append(f"run.py: tally counted a skipped or errored run, got {bench.tally(['pass', 'fail', 'skip', 'error'])}")
    with tempfile.TemporaryDirectory() as tmp:
        open(os.path.join(tmp, "grade.py"), "w").close()
        try:
            bench.assert_no_answers(tmp)
            bad.append("run.py: assert_no_answers did not refuse grade.py in the work folder")
        except RuntimeError:
            pass


def main():
    tasks = sorted(os.path.join(HERE, "tasks", t) for t in os.listdir(os.path.join(HERE, "tasks")))
    bad = []
    check_runner(bad)
    for task in tasks:
        name = os.path.basename(task)
        for need in ("prompt.txt", "fixture", "solution", "grade.py"):
            if not os.path.exists(os.path.join(task, need)):
                bad.append(f"{name}: no {need}")
        with tempfile.TemporaryDirectory() as tmp:
            work = os.path.join(tmp, "w")
            shutil.copytree(os.path.join(task, "fixture"), work)
            before, before_said = grade(task, work)
            solved = os.path.join(tmp, "s")
            shutil.copytree(os.path.join(task, "fixture"), solved)
            shutil.copytree(os.path.join(task, "solution"), solved, dirs_exist_ok=True)
            after, after_said = grade(task, solved)
        if before == SKIP or after == SKIP:
            print(f"skip  {name}: {before_said}")
            continue
        if before == 0:
            bad.append(f"{name}: passes on the untouched fixture")
        elif before != 1:
            bad.append(f"{name}: grader did not fail cleanly on the untouched fixture (exit {before}): {before_said[-400:]}")
        if after != 0:
            bad.append(f"{name}: fails on the reference solution (exit {after}): {after_said[-400:]}")
        print(f"{'ok  ' if before == 1 and after == 0 else 'BAD '}  {name}")
    for b in bad:
        print("error:", b)
    print(f"{len(tasks)} tasks, {len(bad)} problems")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
