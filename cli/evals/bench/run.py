#!/usr/bin/env python3
"""Runs the eval tasks with one or two bla binaries and prints a pass-rate table.

    python3 evals/bench/run.py --model alias-code                      # the bla on PATH
    python3 evals/bench/run.py --bla ./old/bla --bla target/release/bla  # compare two binaries
    python3 evals/bench/run.py --tasks 01,09 --runs 3                  # some tasks, three tries each

Each run copies a task's fixture to a new temporary folder, runs `bla --json -y MODEL PROMPT` there with its own
BLA_HOME (so no session reaches your history), then grades the folder with the task's grade.py, which bla never
sees. The key comes from bla's normal lookup (BLABLADOR_API_KEY or the system keyring); it is never printed.
"""
import argparse, json, os, re, shutil, subprocess, sys, tempfile, time

HERE = os.path.dirname(os.path.abspath(__file__))
PASS, FAIL, SKIP = 0, 1, 77


def verdict_of(code):
    """0 pass, 1 fail, 77 skip; any other exit is the grader failing to run, not a fail."""
    return {PASS: "pass", FAIL: "fail", SKIP: "skip"}.get(code, "error")


def tally(verdicts):
    """(passed, graded, skipped, errored): a grader that failed leaves the run ungraded, never a fail."""
    graded = [v for v in verdicts if v not in ("skip", "error")]
    return sum(v == "pass" for v in graded), len(graded), sum(v == "skip" for v in verdicts), sum(v == "error" for v in verdicts)


def spent(events):
    """(requests, tokens in, tokens out) from bla's JSON events: one usage event per model request that reported it."""
    used = [e for e in events if e.get("type") == "usage"]
    return len(used), sum(e.get("input") or 0 for e in used), sum(e.get("output") or 0 for e in used)


def events_of(text):
    """bla's JSON lines, without any line that is not one (a run stopped in the middle of writing)."""
    out = []
    for line in text.splitlines():
        try:
            event = json.loads(line)
        except ValueError:
            continue
        if isinstance(event, dict):
            out.append(event)
    return out


def assert_no_answers(work):
    """The grader and reference solution stay beside the task, never in the folder bla works in."""
    for name in ("grade.py", "solution"):
        if os.path.exists(os.path.join(work, name)):
            raise RuntimeError(f"answer material {name} is in the work folder given to bla")


def run_one(bla, model, task, timeout, keep):
    tmp = tempfile.mkdtemp(prefix="bla-eval-")
    work, home = os.path.join(tmp, "work"), os.path.join(tmp, "home")
    shutil.copytree(os.path.join(task, "fixture"), work)
    assert_no_answers(work)
    os.makedirs(home)
    # A key kept only in ~/.bla/.apikey would be lost with a fresh BLA_HOME: link to it rather than copy it.
    real = os.path.join(os.path.expanduser("~"), ".bla", ".apikey")
    if os.path.exists(real) and "BLABLADOR_API_KEY" not in os.environ:
        os.symlink(real, os.path.join(home, ".apikey"))
    # The score is this model's: no other stands in for it.
    with open(os.path.join(home, "settings.json"), "w") as f:
        json.dump({"backupModels": []}, f)
    env = dict(os.environ, BLA_HOME=home, BLA_NO_AUTO_UPDATE="1", BLA_NO_UPDATE_CHECK="1", PYTHONDONTWRITEBYTECODE="1",
               BLABLADOR_DATA_DIR=os.path.join(tmp, "data"))  # BLA_HOME does not move the memory shared with the apps
    prompt = open(os.path.join(task, "prompt.txt")).read()
    cmd = [bla, "--json", "-y", "--quiet"] + (["-m", model] if model else []) + [prompt]
    start = time.time()
    note, said_out, stopped = "", "", False
    try:
        r = subprocess.run(cmd, cwd=work, env=env, capture_output=True, text=True, timeout=timeout, stdin=subprocess.DEVNULL)
        said_out = r.stdout
        if r.returncode != 0:
            told = [e.get("message") or e.get("text") or "" for e in events_of(r.stdout) if e.get("type") == "error"]
            note = f"bla exited {r.returncode}: {(told or [r.stderr.strip()])[-1][-200:]}"
            stopped = True
    except subprocess.TimeoutExpired as e:
        note = f"timed out after {timeout}s"
        said_out = (e.stdout or b"").decode(errors="replace") if isinstance(e.stdout, bytes) else (e.stdout or "")
        stopped = True
    took = time.time() - start
    with open(os.path.join(tmp, "bla.jsonl"), "w") as f:
        f.write(said_out)
    requests, tokens_in, tokens_out = spent(events_of(said_out))
    try:
        g = subprocess.run([sys.executable, "-I", os.path.join(task, "grade.py"), work], capture_output=True, text=True, timeout=600)
        verdict = verdict_of(g.returncode)
        said = (g.stdout + g.stderr).strip().splitlines()
        if verdict == "error":
            note = (note + f" [grader exited {g.returncode}]").strip()
        elif verdict == "fail" and stopped:
            verdict = "error"  # the service refused or went away: that says nothing about the harness
        if verdict != "pass" and said:
            note = (note + " " + said[-1]).strip()
    except subprocess.TimeoutExpired:
        verdict = "error"
        note = (note + " [grader timed out]").strip()
    except OSError as e:
        verdict = "error"
        note = (note + f" [grader could not run: {e}]").strip()
    if not keep:
        shutil.rmtree(tmp, ignore_errors=True)
    return {"verdict": verdict, "seconds": round(took, 1), "requests": requests, "input": tokens_in, "output": tokens_out,
            "note": note, "dir": tmp if keep else None, "stopped": stopped}


def run_until_answered(bla, model, task, timeout, keep, pauses=(30, 60, 120)):
    """A run the service cut short (a rate limit, an outage) is tried again after a pause."""
    result = run_one(bla, model, task, timeout, keep)
    for pause in pauses:
        # Only a run the service cut short is tried again; a grader that failed is not the model's fault.
        if result["verdict"] != "error" or not result.get("stopped"):
            break
        time.sleep(pause)
        result = run_one(bla, model, task, timeout, keep)
    return result


def version_of(bla):
    """What `bla --version` says, asked with a home of its own so that it neither reads nor writes yours."""
    with tempfile.TemporaryDirectory() as home:
        env = dict(os.environ, BLA_HOME=home, BLA_NO_UPDATE_CHECK="1", BLABLADOR_NO_KEYRING="1")
        out = subprocess.run([bla, "--version"], env=env, capture_output=True, text=True, stdin=subprocess.DEVNULL).stdout
    found = re.search(r"\d+\.\d+\.\d+", out)
    return found.group(0) if found else "?"


def not_worth_logging(runs, all_tasks, tasks, results):
    """Why these results do not belong in RESULTS.md, or None. A part of the set, or one try each, says too little."""
    if tasks != all_tasks:
        return "only the whole set is logged, not --tasks"
    if runs < 3:
        return "--log needs --runs 3 or more: single tries vary too much"
    if any(r["verdict"] == "error" for r in results):
        return "some runs are ungraded"
    return None


def result_line(day, version, commit, model, runs, results):
    """One row of RESULTS.md. Skipped tasks (no Lean here) are left out of the score and the averages."""
    ran = [r for r in results if r["verdict"] in ("pass", "fail")]
    mean = lambda key: sum(r[key] for r in ran) / len(ran)
    passed = sum(r["verdict"] == "pass" for r in ran)
    return (f"| {day} | {version} | `{commit}` | `{model}` | {passed}/{len(ran)} | {runs} | {mean('requests'):.1f} | "
            f"{mean('input'):,.0f} | {mean('output'):,.0f} | {mean('seconds'):.0f} |\n")


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--bla", action="append", help="a bla binary (repeat to compare two); default: bla on PATH")
    p.add_argument("--model", help="model id; default: bla's own default")
    p.add_argument("--tasks", help="comma-separated task prefixes, e.g. 01,12")
    p.add_argument("--runs", type=int, default=1, help="tries per task and binary")
    p.add_argument("--timeout", type=int, default=900, help="seconds per run")
    p.add_argument("--jobs", type=int, default=4, help="runs at once")
    p.add_argument("--keep", action="store_true", help="keep the work folders and bla's JSON output")
    p.add_argument("--out", help="also write all results as JSON here")
    p.add_argument("--log", action="append", metavar="COMMIT", help="add a line to RESULTS.md, with the commit the bla was built from (once per --bla, in the same order)")
    a = p.parse_args()
    if a.log and (len(a.log) != len(a.bla or ["bla"]) or not a.model):
        p.error("--log needs one commit for each --bla, and --model, so the line says what was measured")
    blas = [os.path.abspath(b) if (os.sep in b or (os.altsep and os.altsep in b)) else b for b in (a.bla or ["bla"])]
    names = all_tasks = sorted(os.listdir(os.path.join(HERE, "tasks")))
    if a.tasks:
        wanted = a.tasks.split(",")
        names = [n for n in names if any(n.startswith(w) for w in wanted)]
    from concurrent.futures import ThreadPoolExecutor
    jobs = {}
    with ThreadPoolExecutor(a.jobs) as pool:
        # The binaries take turns, so a slow hour of the service hits them alike.
        for i in range(a.runs):
            for n in names:
                for b in blas:
                    jobs[(b, n, i)] = pool.submit(run_until_answered, b, a.model, os.path.join(HERE, "tasks", n), a.timeout, a.keep)
    results = {k: f.result() for k, f in jobs.items()}
    width = max(len(n) for n in names)
    print(f"{'task':<{width}}  " + "  ".join(f"{os.path.basename(b) if len(blas) == 1 else f'bla {i + 1}':>10}" for i, b in enumerate(blas)))
    for n in names:
        cells = []
        for b in blas:
            vs = [results[(b, n, i)]["verdict"] for i in range(a.runs)]
            passed, graded, skipped, errored = tally(vs)
            if skipped == len(vs):
                cell = "skip"
            elif errored == len(vs):
                cell = "error"
            else:
                cell = f"{passed}/{graded}" + (f" +{errored}err" if errored else "")
            cells.append(f"{cell:>10}")
        print(f"{n:<{width}}  " + "  ".join(cells))
        for b in blas:
            for i in range(a.runs):
                r = results[(b, n, i)]
                if r["note"]:
                    print(f"{'':<{width}}    {'' if len(blas) == 1 else f'bla {blas.index(b) + 1}: '}{r['note'][:160]}")
    print()
    for i, b in enumerate(blas):
        mine = [r for (bb, _, _), r in results.items() if bb == b]
        passed, graded, skipped, errored = tally([r["verdict"] for r in mine])
        rate = 100 * passed / graded if graded else 0
        extra = f", {errored} ungraded (the grader or the service failed)" if errored else ""
        print(f"bla {i + 1} ({b}): {passed}/{graded} passed, {rate:.0f}%  model: {a.model or 'default'}{extra}")
        ran = [r for r in mine if r["verdict"] in ("pass", "fail")] or mine
        mean = lambda key: sum(r[key] for r in ran) / len(ran)
        print(f"       per run: {mean('requests'):.1f} requests, {mean('input'):,.0f} tokens in, {mean('output'):,.0f} out, {mean('seconds'):.0f} s")
    for b, commit in zip(blas, a.log or []):
        mine = [r for (bb, _, _), r in results.items() if bb == b]
        why = not_worth_logging(a.runs, all_tasks, names, mine)
        if why:
            print(f"Not logged ({commit}): {why}.")
            continue
        with open(os.path.join(HERE, "RESULTS.md"), "a") as f:
            f.write(result_line(time.strftime("%Y-%m-%d"), version_of(b), commit, a.model, a.runs, mine))
        print(f"Added a line to RESULTS.md for {commit}.")
    if a.out:
        with open(a.out, "w") as f:
            json.dump([{"bla": b, "task": n, "run": i, **r} for (b, n, i), r in results.items()], f, indent=1)


if __name__ == "__main__":
    main()
