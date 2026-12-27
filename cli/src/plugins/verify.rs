//! Opt-in independent review of a change (`AuditSpec`), ported from Ling-Harness's verification-v2.
//!
//! The tool is in the `verify` tool group, so it is only sent to the model once that group is turned on. It runs an
//! independent reviewer child in careful mode with the user's request verbatim and the change set (git diff from a
//! base ref plus untracked files). The reviewer returns a JSON report; the harness validates it mechanically:
//! quote sources must appear in the request, authority citations must lie outside the change set (or name
//! `git show <base>:<path>`), witness commands are re-run and their output matched, targeted tests are re-run and
//! their exit codes reconciled. A failing targeted test becomes a required P1 finding. The report is saved under
//! the system temp directory and a digest is returned to the main agent; P0/P1 findings trigger one rework nudge.

use crate::plugin::{Ctx, Kind, Plugin, Session, Tool, ToolCtx, ToolOutput};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_DIFF_CHARS: usize = 80_000;
const MAX_CHECKS: usize = 20;
const MAX_NOT_CHECKED: usize = 8;
const MAX_FINDINGS: usize = 6;
const MAX_TARGETED: usize = 3;
const MAX_NOTES: usize = 4;
const WITNESS_TIMEOUT: Duration = Duration::from_secs(60);
const REPORT_TEXT_CAP: usize = 100_000;

/// What a command runner returned: the exit code (`None` when it timed out or was killed) and the combined output.
pub struct Ran {
    pub code: Option<i32>,
    pub output: String,
}

/// The seam used to re-run witness commands and targeted tests; tests substitute a fake.
pub trait Runner: Send + Sync {
    fn run(&self, command: &str, timeout: Duration) -> Result<Ran, String>;
}

struct ShellRunner<'a> {
    cwd: PathBuf,
    cancel: &'a AtomicBool,
}

impl Runner for ShellRunner<'_> {
    fn run(&self, command: &str, timeout: Duration) -> Result<Ran, String> {
        let (shell, flag) = crate::util::shell();
        let mut cmd = std::process::Command::new(shell);
        cmd.arg(flag).arg(command).current_dir(&self.cwd);
        match crate::util::run(cmd, b"", timeout, self.cancel) {
            Ok(done) => {
                let mut output = String::from_utf8_lossy(&done.stdout).to_string();
                let err = String::from_utf8_lossy(&done.stderr);
                if !err.trim().is_empty() {
                    if !output.is_empty() && !output.ends_with('\n') {
                        output.push('\n');
                    }
                    output.push_str(&err);
                }
                Ok(Ran { code: done.code, output })
            }
            Err(e) => Err(e.to_string()),
        }
    }
}

fn norm(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn failure_count(text: &str) -> Option<u64> {
    let lower = text.to_lowercase();
    let bytes = lower.as_bytes();
    // First look for "<n> failed/failures" (cargo's "test result: FAILED. 1 failed"), ignoring "<n> passed".
    let mut i = 0;
    while let Some(found) = lower[i..].find("fail") {
        let at = i + found;
        if lower[at..].starts_with("failed") || lower[at..].starts_with("failure") {
            let mut j = at;
            while j > 0 && matches!(bytes[j - 1], b' ' | b':' | b'=') {
                j -= 1;
            }
            let end = j;
            while j > 0 && bytes[j - 1].is_ascii_digit() {
                j -= 1;
            }
            if j < end {
                if let Ok(n) = lower[j..end].parse::<u64>() {
                    return Some(n);
                }
            }
        }
        i = at + 4;
    }
    // Then "<failed|failures>[:= ]<n>".
    let mut i = 0;
    while let Some(found) = lower[i..].find("fail") {
        let at = i + found;
        let word = if lower[at..].starts_with("failures") {
            "failures"
        } else if lower[at..].starts_with("failed") {
            "failed"
        } else {
            i = at + 4;
            continue;
        };
        let rest = &lower[at + word.len()..];
        let trimmed = rest.trim_start_matches([':', '=', ' ', '\t']);
        let digits: String = trimmed.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() && digits.len() < trimmed.len() {
            if let Ok(n) = digits.parse::<u64>() {
                return Some(n);
            }
        }
        i = at + word.len();
    }
    None
}

/// Whether what the reviewer pasted matches what the command actually printed: a normalised substring, a
/// majority of the pasted lines (with at least one substantive line), or the same failure count.
pub fn matches_output(observed: &str, actual: &str) -> bool {
    let o = norm(observed);
    let a = norm(actual);
    if o.is_empty() {
        return false;
    }
    if a.contains(&o) {
        return true;
    }
    let lines: Vec<&str> = observed.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if !lines.is_empty() {
        let hits = lines.iter().filter(|l| actual.contains(**l)).count();
        let substantive = lines.iter().any(|l| l.chars().count() >= 10 && l.chars().any(|c| c.is_alphanumeric()));
        if hits > 0 && hits * 2 >= lines.len() && substantive {
            return true;
        }
    }
    match (failure_count(observed), failure_count(actual)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// The path in an authority citation (`path:line` or `path`), if it names a local file.
fn cited_path(reference: &str) -> Option<String> {
    let r = reference.trim().trim_start_matches("file:").trim();
    if r.is_empty() || r.starts_with("git ") || r.contains("://") {
        return None;
    }
    let path = r.split(':').next().unwrap_or(r).trim();
    (!path.is_empty()).then(|| path.to_string())
}

/// Whether an authority citation lies outside the change set (or is a `git show <base>:<path>` of the pre-change
/// version, which is also outside it). Only `git show` of the exact base commit (full or unambiguous prefix) counts.
pub fn authority_outside_change(reference: &str, changed: &[String], base: &str) -> bool {
    let r = reference.trim();
    if r.is_empty() {
        return false;
    }
    if let Some(rest) = r.strip_prefix("git show ") {
        let Some((rev, path)) = rest.trim().split_once(':') else { return false };
        let rev = rev.trim();
        let base_matches = !base.is_empty() && (rev == base || (rev.len() >= 7 && base.starts_with(rev)));
        return base_matches && !path.trim().is_empty();
    }
    match cited_path(r) {
        Some(path) => !changed.iter().any(|c| c == &path || c.ends_with(&format!("/{path}")) || path.ends_with(&format!("/{c}"))),
        None => false,
    }
}

/// Splits a command into words when it contains no shell operators; None for anything that could chain or redirect.
fn simple_command_words(command: &str) -> Option<Vec<String>> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in command.chars() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                } else if matches!(c, '$' | '`' | '(' | ')') {
                    return None;
                } else {
                    cur.push(c);
                }
            }
            None => {
                if c == '\'' || c == '"' {
                    quote = Some(c);
                } else if matches!(c, ';' | '|' | '&' | '>' | '<' | '`' | '$' | '\n' | '(' | ')') {
                    return None;
                } else if c.is_whitespace() {
                    if !cur.is_empty() {
                        words.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(c);
                }
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if !cur.is_empty() {
        words.push(cur);
    }
    (!words.is_empty()).then_some(words)
}

/// Whether a command's final exit code is the test runner's own (no pipe, chain or `|| true` swallowing it).
pub fn preserves_exit_code(command: &str) -> bool {
    simple_command_words(command).is_some()
}

/// Whether the harness may run this reviewer-reported command: a known test/build/read-only program, with no shell
/// operators. Everything else is refused and the finding/test is downgraded.
pub fn command_allowed(command: &str) -> bool {
    let Some(words) = simple_command_words(command) else { return false };
    let program = words[0].rsplit('/').next().unwrap_or(&words[0]);
    let program = program.to_ascii_lowercase();
    match program.as_str() {
        "cargo" | "pytest" | "npm" | "npx" | "pnpm" | "yarn" | "go" | "swift" | "xcodebuild" | "gradle" | "gradlew" | "mvn" | "mvnw" | "make" | "cmake" | "ctest" | "dotnet" | "bundle" | "rspec" | "rake" | "tox" | "nox" | "poetry" | "uv" | "bazel" | "buck" => true,
        "python" | "python3" => words.iter().any(|w| w == "-m") && words.iter().any(|w| w == "pytest" || w == "unittest"),
        "node" => words.iter().any(|w| w == "--test"),
        "git" => words.get(1).is_some_and(|sub| matches!(sub.as_str(), "diff" | "show" | "status" | "log" | "grep" | "blame")),
        "ls" | "wc" | "head" | "tail" | "cat" | "grep" | "rg" | "stat" | "file" => true,
        "find" => !words.iter().any(|w| matches!(w.as_str(), "-delete" | "-exec" | "-execdir" | "-ok" | "-okdir" | "-fprint" | "-fprint0" | "-fprintf" | "-fls")),
        _ => false,
    }
}

fn str_list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
        .unwrap_or_default()
}

fn truncate_list(value: &mut Value, key: &str, max: usize, warnings: &mut Vec<String>) {
    if let Some(a) = value.get_mut(key).and_then(|v| v.as_array_mut()) {
        if a.len() > max {
            a.truncate(max);
            warnings.push(format!("{key} was truncated to {max} entries."));
        }
    }
}

/// A validated report: the normalised JSON, warnings, and the P0/P1 findings that deserve a rework round.
pub struct Validation {
    pub report: Value,
    pub warnings: Vec<String>,
    pub p0_p1: Vec<Value>,
}

fn finding_line(f: &Value) -> String {
    let priority = f["priority"].as_str().unwrap_or("P2");
    let class = f["class"].as_str().unwrap_or("DEFECT");
    let basis = f["basis"].as_str().unwrap_or("reasoning");
    let title = f["title"].as_str().unwrap_or("(untitled)");
    let place = f["where"].as_str().unwrap_or("");
    let why = f["why"].as_str().unwrap_or("");
    let mut line = format!("[{priority}] ({class}, {basis}) {title}");
    if !place.is_empty() {
        line.push_str(&format!(" — {place}"));
    }
    if !why.is_empty() {
        line.push_str(&format!("\n    {why}"));
    }
    if let Some(cmd) = f["evidence"]["command"].as_str().filter(|c| !c.is_empty()) {
        line.push_str(&format!("\n    witness: `{cmd}`"));
    }
    line
}

/// Mechanically validates a reviewer report against the request, the change set and a command runner.
pub fn validate_report(raw: &Value, request: &str, changed: &[String], base: &str, runner: &dyn Runner) -> Validation {
    let mut warnings = Vec::new();
    let mut report = raw.clone();
    if !report.is_object() {
        report = json!({});
        warnings.push("The report was not a JSON object; treated as empty.".into());
    }
    // Reading: keep the structured fields and cap list lengths.
    if !report.get("reading").is_some_and(|r| r.is_object()) {
        report["reading"] = json!({});
        warnings.push("The report had no reading section.".into());
    }
    for (key, max) in [("deliverables", 12usize), ("constraints", 24), ("process", 8)] {
        truncate_list(&mut report["reading"], key, max, &mut warnings);
    }
    // Checks: a quote source must appear verbatim in the request; otherwise the check becomes advisory.
    truncate_list(&mut report, "checks", MAX_CHECKS, &mut warnings);
    if let Some(checks) = report.get_mut("checks").and_then(|v| v.as_array_mut()) {
        for check in checks.iter_mut() {
            if !check.is_object() {
                continue;
            }
            let kind = check["source"]["kind"].as_str().unwrap_or("inferred").to_string();
            if kind == "quote" {
                let quote = check["source"]["text"].as_str().or_else(|| check["source"]["quote"].as_str()).unwrap_or("").trim().to_string();
                if quote.is_empty() || !request.contains(&quote) {
                    check["source"]["kind"] = json!("inferred");
                    check["advisory"] = json!(true);
                    warnings.push(format!("A quote source did not appear verbatim in the request: {:?}", crate::util::clip(&quote, 80)));
                }
            }
        }
    }
    // Findings: validate the basis and compute priority.
    truncate_list(&mut report, "findings", MAX_FINDINGS, &mut warnings);
    let mut findings: Vec<Value> = report.get("findings").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    for finding in findings.iter_mut() {
        if !finding.is_object() {
            continue;
        }
        let class = finding["class"].as_str().unwrap_or("DEFECT").to_string();
        let mut basis = finding["basis"].as_str().unwrap_or("reasoning").to_string();
        let evidence = finding.get("evidence").cloned().unwrap_or_else(|| json!({}));
        let mut valid_basis = basis == "reasoning";
        match basis.as_str() {
            "authority" => {
                let reference = evidence["ref"].as_str().unwrap_or("");
                if authority_outside_change(reference, changed, base) {
                    valid_basis = true;
                } else {
                    warnings.push(format!(
                        "An authority citation did not lie outside the change set: {:?}",
                        crate::util::clip(reference, 100)
                    ));
                }
            }
            "witness" => {
                let command = evidence["command"].as_str().unwrap_or("");
                let observed = evidence["observed"].as_str().unwrap_or("");
                if command.trim().is_empty() || observed.trim().is_empty() {
                    warnings.push("A witness finding had no command or observed output.".into());
                } else if !command_allowed(command) {
                    warnings.push(format!("A witness command is not on the allowed read-only/test list and was not run: `{}`", crate::util::clip(command, 100)));
                } else {
                    match runner.run(command, WITNESS_TIMEOUT) {
                        Ok(ran) => {
                            if matches_output(observed, &ran.output) {
                                valid_basis = true;
                            } else {
                                warnings.push(format!("A witness command's output did not match the report: `{}`", crate::util::clip(command, 100)));
                            }
                        }
                        Err(e) => warnings.push(format!("A witness command could not be re-run (`{}`): {e}", crate::util::clip(command, 80))),
                    }
                }
            }
            _ => {}
        }
        if basis == "reasoning" || !valid_basis {
            basis = "reasoning".into();
            finding["basis"] = json!("reasoning");
        }
        let defect = class == "DEFECT";
        let priority = if defect && (basis == "authority" || basis == "witness") {
            match finding["priority"].as_str() {
                Some("P0") => "P0",
                _ => "P1",
            }
        } else {
            "P2"
        };
        finding["priority"] = json!(priority);
        if basis == "authority" || basis == "witness" {
            if finding["trigger"].as_str().is_none_or(|t| t.trim().is_empty()) {
                warnings.push(format!("A finding with basis {basis} has no concrete trigger."));
            }
        }
    }
    // Targeted tests: re-run and reconcile the exit code; a failing test becomes a required blocker finding.
    truncate_list(&mut report, "targeted_tests", MAX_TARGETED, &mut warnings);
    let mut targeted: Vec<Value> = report.get("targeted_tests").and_then(|v| v.as_array()).cloned().unwrap_or_default();
    let mut synthesized: Vec<Value> = Vec::new();
    for test in targeted.iter_mut() {
        if !test.is_object() {
            continue;
        }
        let command = test["command"].as_str().unwrap_or("").trim().to_string();
        let file = test["file"].as_str().unwrap_or("").to_string();
        let claimed = test["outcome"].as_str().unwrap_or("").to_lowercase();
        if command.is_empty() {
            test["mismatched"] = json!(true);
            warnings.push(format!("A targeted test for {file} had no command."));
            continue;
        }
        if !preserves_exit_code(&command) {
            test["mismatched"] = json!(true);
            warnings.push(format!(
                "A targeted test command can swallow its exit code (pipe/chain/|| true) and is not counted as verified: `{}`",
                crate::util::clip(&command, 100)
            ));
            continue;
        }
        if !command_allowed(&command) {
            test["mismatched"] = json!(true);
            warnings.push(format!("A targeted test command is not on the allowed test list and was not run: `{}`", crate::util::clip(&command, 100)));
            continue;
        }
        match runner.run(&command, WITNESS_TIMEOUT) {
            Ok(ran) => {
                test["actual_exit"] = json!(ran.code);
                let Some(code) = ran.code else {
                    test["mismatched"] = json!(true);
                    warnings.push(format!("A targeted test timed out or was killed; its outcome is unknown: `{}`", crate::util::clip(&command, 100)));
                    continue;
                };
                let actual_pass = code == 0;
                let claimed_pass = claimed == "pass";
                if !actual_pass {
                    // The harness observed a failure: that is a blocker whatever the reviewer claimed.
                    if claimed_pass || claimed != "fail" {
                        test["mismatched"] = json!(true);
                        warnings.push(format!(
                            "A targeted test claimed {claimed} but the re-run exited with {code}: `{}`",
                            crate::util::clip(&command, 100)
                        ));
                    }
                    let already = findings.iter().any(|f| {
                        f["class"] == "DEFECT" && f["basis"] == "witness" && f["evidence"]["command"].as_str().is_some_and(|c| norm(c) == norm(&command))
                    });
                    if !already {
                        synthesized.push(json!({
                            "class": "DEFECT",
                            "priority": "P1",
                            "title": format!("Targeted test failed: {}", if file.is_empty() { crate::util::clip(&command, 60) } else { file.as_str() }),
                            "where": file,
                            "why": format!("The harness re-ran the targeted test command and it exited with {code}."),
                            "basis": "witness",
                            "evidence": {"command": command, "observed": crate::util::clip(ran.output.trim(), 1000)},
                            "trigger": "running the targeted test command",
                            "required": true
                        }));
                    }
                } else if claimed == "fail" {
                    test["mismatched"] = json!(true);
                    warnings.push(format!("A targeted test claimed fail but the re-run exited 0: `{}`", crate::util::clip(&command, 100)));
                }
            }
            Err(e) => {
                test["mismatched"] = json!(true);
                warnings.push(format!("A targeted test could not be re-run (`{}`): {e}", crate::util::clip(&command, 80)));
            }
        }
    }
    report["targeted_tests"] = Value::from(targeted.clone());
    findings.extend(synthesized);
    report["findings"] = Value::from(findings.clone());
    // not_checked: when there are no targeted tests, say why the tests could not be run.
    truncate_list(&mut report, "not_checked", MAX_NOT_CHECKED, &mut warnings);
    if targeted.is_empty() {
        let mentioned = str_list(&report["not_checked"]).iter().any(|s| s.to_lowercase().contains("test"));
        if !mentioned {
            warnings.push("No targeted tests were recorded and not_checked does not say why tests could not be run.".into());
        }
    }
    truncate_list(&mut report, "notes", MAX_NOTES, &mut warnings);
    let p0_p1: Vec<Value> = findings
        .iter()
        .filter(|f| matches!(f["priority"].as_str(), Some("P0") | Some("P1")))
        .cloned()
        .collect();
    Validation { report, warnings, p0_p1 }
}

/// A human-readable digest of a validated report, capped in size.
pub fn digest(v: &Validation, report_path: &Path) -> String {
    let mut out = String::new();
    let reading = &v.report["reading"];
    if let Some(goal) = reading["goal"].as_str().filter(|g| !g.trim().is_empty()) {
        out.push_str(&format!("Goal read by the reviewer: {}\n", goal.trim()));
    }
    for (key, label) in [("deliverables", "Deliverables"), ("constraints", "Constraints"), ("process", "Process")] {
        let items = str_list(&reading[key]);
        if !items.is_empty() {
            out.push_str(&format!("{label}: {}\n", items.iter().map(|s| crate::util::clip(s, 160).to_string()).collect::<Vec<_>>().join("; ")));
        }
    }
    let checks = v.report["checks"].as_array().cloned().unwrap_or_default();
    if !checks.is_empty() {
        let mut counts: Map<String, Value> = Map::new();
        for c in &checks {
            let status = c["status"].as_str().unwrap_or("UNCHECKED").to_string();
            let n = counts.get(&status).and_then(|v| v.as_u64()).unwrap_or(0) + 1;
            counts.insert(status, json!(n));
        }
        let summary: Vec<String> = counts.iter().map(|(k, v)| format!("{k} {}", v.as_u64().unwrap_or(0))).collect();
        out.push_str(&format!("Checks ({}): {}\n", checks.len(), summary.join(", ")));
    }
    if v.p0_p1.is_empty() {
        out.push_str("Findings: no P0/P1 blockers.\n");
    } else {
        out.push_str(&format!("Findings needing a fix ({}):\n", v.p0_p1.len()));
        for f in &v.p0_p1 {
            out.push_str(&format!("  {}\n", finding_line(f)));
        }
    }
    let advisory: Vec<&Value> = v.report["findings"].as_array().into_iter().flatten().filter(|f| f["priority"] == "P2").collect();
    if !advisory.is_empty() {
        out.push_str("Advisory findings:\n");
        for f in advisory {
            out.push_str(&format!("  {}\n", finding_line(f)));
        }
    }
    let tests = v.report["targeted_tests"].as_array().cloned().unwrap_or_default();
    if !tests.is_empty() {
        out.push_str("Targeted tests (re-run by the harness):\n");
        for t in &tests {
            out.push_str(&format!(
                "  {} — {} -> {} (actual exit {:?})\n",
                t["file"].as_str().unwrap_or("?"),
                crate::util::clip(t["command"].as_str().unwrap_or(""), 120),
                t["outcome"].as_str().unwrap_or("?"),
                t["actual_exit"]
            ));
        }
    }
    let not_checked = str_list(&v.report["not_checked"]);
    if !not_checked.is_empty() {
        out.push_str("Not checked:\n");
        for item in &not_checked {
            out.push_str(&format!("  - {}\n", crate::util::clip(item, 240)));
        }
    }
    let notes = str_list(&v.report["notes"]);
    if !notes.is_empty() {
        out.push_str("Notes:\n");
        for item in &notes {
            out.push_str(&format!("  - {}\n", crate::util::clip(item, 240)));
        }
    }
    if !v.warnings.is_empty() {
        out.push_str("Validation warnings:\n");
        for w in &v.warnings {
            out.push_str(&format!("  - {w}\n"));
        }
    }
    out.push_str(&format!("\nFull report: {}\n", report_path.display()));
    if out.chars().count() > REPORT_TEXT_CAP {
        out = out.chars().take(REPORT_TEXT_CAP).collect();
    }
    out
}

fn git(cwd: &Path, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("git").current_dir(cwd).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

fn reviewer_prompt() -> &'static str {
    "You are an independent reviewer giving a change a second look. You are not the implementer and not a judge: \
     you do not issue a PASS and you do not decide whether the task is complete.\n\n\
     You get the user's request verbatim and the change set (base ref, changed files, diff, untracked files). You \
     can read files and run commands yourself, including `git diff <base>`.\n\n\
     Work in this order:\n\
     1. Read the request and write your structured reading BEFORE looking at the implementation: goal, deliverables, \
     constraints (names, shapes, exact strings, ordering, boundaries, formats, things not to touch), process.\n\
     2. List the checks you will run (up to 20). Each is one falsifiable statement; its source is either kind=quote \
     (text copied verbatim from the request) or kind=inferred (your reasoning). Cover the request's literal API \
     surface: every identifier, type/function name, constant, enum value and exact error string it pins down.\n\
     3. Locate the tests that describe this feature (up to 3 files) and record them in targeted_tests with file, \
     exact command (a single test/build command with no shell operators or `|| true`) and your expected outcome. \
     You do not need to run them yourself: the harness re-runs each command and reconciles its real exit code. A \
     failing targeted test is a required blocker (the harness adds it as one even if you marked it pass).\n\
     4. For each check record expectation, where (path:line or \"no change found\"), observed, status (ALIGNED, \
     DIVERGED, UNCOVERED, UNCHECKED, NOT_APPLICABLE) and basis. Expectations come only from the request, existing \
     tests/siblings/docs, or the pre-change version (`git show <base>:<path>`), never from the change itself.\n\
     - basis=authority: cite evidence.ref + quote, or quote the request; the reference must lie outside the change \
     set (or be `git show <base>:<path>`).\n\
     - basis=witness: name a read-only or test command on the allowed list (cargo, pytest, npm, go, swift, git diff/show, \
     ls, grep, …) and paste its real output in evidence.observed. The harness re-runs it and checks the output \
     (normalised substring, per-line majority, or matching failure counts). A mismatch or a disallowed command \
     downgrades the finding to advisory.\n\
     - basis=reasoning: you read the code; advisory only, never triggers a fix round.\n\
     Findings: class DEFECT (real wrong behavior), QUALITY or OBSERVATION (advisory). Every finding with basis \
     authority or witness must carry a concrete trigger: the input/state that produces the wrong result. Try once to \
     refute each finding yourself before submitting it.\n\
     5. Write not_checked: what you did not check and why (no time, missing tool, out of scope). If no tests could be \
     located or run, say exactly that in not_checked.\n\n\
     Rules: start from the diff and stay in its blast radius. Never modify the project or commit. Write scratch files \
     only under /tmp. No full test suites. At most one probe per check. Never pad: six weak checks bury the one that \
     matters.\n\n\
     Deliver ONLY a JSON object (no prose, no code fence) with this shape:\n\
     {\"reading\":{\"goal\":\"\",\"deliverables\":[],\"constraints\":[],\"process\":[]},\
     \"checks\":[{\"statement\":\"\",\"source\":{\"kind\":\"quote|inferred\",\"text\":\"\",\"reasoning\":\"\"},\
     \"status\":\"ALIGNED|DIVERGED|UNCOVERED|UNCHECKED|NOT_APPLICABLE\",\"basis\":\"authority|witness|reasoning\",\
     \"evidence\":{\"ref\":\"\",\"quote\":\"\",\"command\":\"\",\"observed\":\"\"}}],\
     \"not_checked\":[\"\"],\
     \"findings\":[{\"class\":\"DEFECT|QUALITY|OBSERVATION\",\"title\":\"\",\"where\":\"path:line\",\"why\":\"\",\
     \"basis\":\"authority|witness|reasoning\",\"evidence\":{\"ref\":\"\",\"quote\":\"\",\"command\":\"\",\"observed\":\"\"},\"trigger\":\"\"}],\
     \"targeted_tests\":[{\"file\":\"\",\"command\":\"\",\"outcome\":\"pass|fail\",\"failed\":0}],\
     \"notes\":[\"\"]}"
}

/// Extracts the JSON report from a reviewer answer (accepting a fenced block or surrounding prose).
pub fn parse_report(answer: &str) -> Result<Value, String> {
    let text = answer.trim();
    let start = text.find('{').ok_or("No JSON object in the reviewer's answer.")?;
    let end = text.rfind('}').ok_or("No JSON object in the reviewer's answer.")?;
    if end < start {
        return Err("No JSON object in the reviewer's answer.".into());
    }
    serde_json::from_str::<Value>(&text[start..=end]).map_err(|e| format!("The reviewer's report is not valid JSON: {e}"))
}

struct Inner {
    base: Mutex<Option<String>>,
    request: Mutex<String>,
    model: Mutex<String>,
    pending: Mutex<Option<String>>,
    rework_used: Mutex<bool>,
}

pub struct Verify {
    inner: Arc<Inner>,
}

impl Verify {
    pub fn new() -> Verify {
        Verify {
            inner: Arc::new(Inner {
                base: Mutex::new(None),
                request: Mutex::new(String::new()),
                model: Mutex::new(blablador_models::DEFAULT_MODEL.to_string()),
                pending: Mutex::new(None),
                rework_used: Mutex::new(false),
            }),
        }
    }
}

struct AuditSpecTool {
    inner: Arc<Inner>,
}

impl Tool for AuditSpecTool {
    fn name(&self) -> &str {
        "AuditSpec"
    }
    fn description(&self) -> &str {
        "Independent review of the current change (opt-in via the verify tool group). A fresh reviewer gets the user's \
         request verbatim and the git change set from a base ref; it returns a structured report and the harness \
         mechanically validates it: quote sources must appear in the request, authority citations must lie outside the \
         change set, witness commands are re-run and their output matched, targeted tests are re-run and their exit \
         codes reconciled. A failing targeted test becomes a required P1 finding. Returns a digest and saves the full \
         report under the temp directory. Use after a non-trivial change before claiming it is done; do not fix the \
         code in the review."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {
            "base": {"type": "string", "description": "Git ref to diff against (default: HEAD at session start)"},
            "focus": {"type": "string", "description": "Optional extra focus for the reviewer"}
        }})
    }
    fn kind(&self, _: &Value) -> Kind {
        // It runs the reviewer and re-runs reported commands, so it is an Exec call and asks every time.
        Kind::Exec
    }
    fn always_asks(&self, _: &Value) -> bool {
        true
    }
    fn ask_reason(&self, _: &Value) -> Option<String> {
        Some("it starts an independent reviewer and re-runs the test/witness commands it reports (only commands on the allowed test/read-only list)".into())
    }
    fn summary(&self, args: &Value) -> String {
        args["base"].as_str().map(|b| format!("review since {b}")).unwrap_or_else(|| "independent review".into())
    }
    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        let cwd = ctx.cwd;
        if git(cwd, &["rev-parse", "--is-inside-work-tree"]).as_deref() != Some("true") {
            return ToolOutput::err("AuditSpec needs a git repository to compute the change set.");
        }
        let base = args["base"]
            .as_str()
            .filter(|b| !b.trim().is_empty())
            .map(String::from)
            .or_else(|| self.inner.base.lock().unwrap().clone())
            .unwrap_or_else(|| "HEAD".into());
        let Some(base_sha) = git(cwd, &["rev-parse", "--verify", &format!("{base}^{{commit}}")]) else {
            return ToolOutput::err(format!("Cannot resolve base ref {base} to a commit."));
        };
        let request = self.inner.request.lock().unwrap().clone();
        if request.trim().is_empty() {
            return ToolOutput::err("AuditSpec has no user request to review against.");
        }
        let mut changed: Vec<String> = git(cwd, &["diff", "--name-only", &base_sha]).map(|s| s.lines().map(String::from).collect()).unwrap_or_default();
        let untracked = git(cwd, &["ls-files", "--others", "--exclude-standard"]).map(|s| s.lines().map(String::from).collect::<Vec<_>>()).unwrap_or_default();
        for u in &untracked {
            if !changed.contains(u) {
                changed.push(u.clone());
            }
        }
        if changed.is_empty() {
            return ToolOutput::ok("AuditSpec: no changes against the base ref; nothing to review.");
        }
        let diff = git(cwd, &["diff", &base_sha]).unwrap_or_default();
        let diff = crate::util::clip(&diff, MAX_DIFF_CHARS).to_string();
        let mut material = format!("User request (verbatim):\n<request>\n{request}\n</request>\n\nBase ref: {base_sha}\nChanged files:\n");
        for f in &changed {
            material.push_str(&format!("- {f}\n"));
        }
        material.push_str("\nDiff (truncated to 80k characters):\n<diff>\n");
        material.push_str(&diff);
        material.push_str("\n</diff>\n");
        if !untracked.is_empty() {
            material.push_str("\nUntracked files (new, not in the diff):\n");
            for f in &untracked {
                let path = cwd.join(f);
                let head = std::fs::read_to_string(&path).map(|t| crate::util::clip(&t, 4000).to_string()).unwrap_or_default();
                material.push_str(&format!("--- {f} ---\n{head}\n"));
            }
        }
        if let Some(focus) = args["focus"].as_str().filter(|f| !f.trim().is_empty()) {
            material.push_str(&format!("\nExtra focus from the caller: {focus}\n"));
        }
        let model = self.inner.model.lock().unwrap().clone();
        let profile = crate::agent_type::AgentType {
            name: "reviewer".into(),
            description: "Independent read-only reviewer for AuditSpec".into(),
            mode: "careful".into(),
            tools: Some(vec!["read".into(), "grep".into(), "glob".into(), "bash".into()]),
            disallowed: Vec::new(),
            model: None,
            prompt: reviewer_prompt().to_string(),
            source: "built-in".into(),
            notes: Vec::new(),
        };
        let timeout_ms = std::env::var("BLA_VERIFY_TIMEOUT_MS").ok().and_then(|v| v.trim().parse::<u64>().ok()).filter(|n| *n > 0).unwrap_or(45 * 60 * 1000);
        let timeout = Duration::from_millis(timeout_ms);
        let max_turns = std::env::var("BLA_VERIFY_MAX_TURNS").ok().and_then(|v| v.trim().parse::<usize>().ok()).filter(|n| *n > 0).unwrap_or(100);
        let runner = ShellRunner { cwd: cwd.to_path_buf(), cancel: ctx.cancel };
        let mut prompt = material.clone();
        let mut last_error = String::new();
        for attempt in 0..2 {
            if attempt > 0 {
                prompt = format!("{material}\n\nYour previous answer was rejected: {last_error}\nReply with ONLY the JSON report.");
            }
            let id = crate::registry::new_id();
            let handle = Arc::new(Mutex::new(crate::registry::Handle::start(
                &id,
                crate::registry::Kind::Task,
                crate::registry::self_id().as_deref(),
                "AuditSpec reviewer",
                &model,
            )));
            handle.lock().unwrap().under("reviewer");
            handle.lock().unwrap().state(crate::registry::State::Working);
            let cancel = ctx.cancel;
            let spec = crate::child::Spec {
                prompt: &prompt,
                model: &model,
                profile: profile.clone(),
                cwd,
                resume: None,
                system: None,
                env: vec![("BLA_MAX_STEPS".into(), max_turns.to_string())],
                timeout,
                log: crate::registry::log_of(&id),
                quiet: true,
            };
            let report = crate::child::run(spec, &handle, &cancel, &|_| {});
            handle.lock().unwrap().state(crate::registry::State::Done);
            let outcome = match report {
                Ok(r) => r,
                Err(e) => return ToolOutput::err(format!("The reviewer could not run: {e}")),
            };
            match parse_report(&outcome.outcome.answer) {
                Ok(raw) => {
                    let validation = validate_report(&raw, &request, &changed, &base_sha, &runner);
                    // A fresh private directory per report: not pre-creatable by another process, owner-only (0700),
                    // and the report file itself is created owner-only (0600).
                    let dir = std::env::temp_dir().join(format!("bla-verify-{}", crate::util::random_hex(10)));
                    #[cfg(unix)]
                    let created = {
                        use std::os::unix::fs::DirBuilderExt;
                        std::fs::DirBuilder::new().mode(0o700).create(&dir).is_ok()
                    };
                    #[cfg(not(unix))]
                    let created = std::fs::create_dir(&dir).is_ok();
                    if !created {
                        return ToolOutput::err("Could not create a private directory for the review report.");
                    }
                    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                    let path = dir.join(format!("{stamp}-{}.json", crate::util::random_hex(6)));
                    let saved = serde_json::to_string_pretty(&validation.report).unwrap_or_else(|_| "{}".into());
                    {
                        #[cfg(unix)]
                        use std::os::unix::fs::OpenOptionsExt;
                        let mut options = std::fs::OpenOptions::new();
                        options.write(true).create_new(true);
                        #[cfg(unix)]
                        options.mode(0o600);
                        if let Ok(mut file) = options.open(&path) {
                            use std::io::Write;
                            let _ = file.write_all(saved.as_bytes());
                        }
                    }
                    let text = digest(&validation, &path);
                    if validation.p0_p1.is_empty() {
                        *self.inner.pending.lock().unwrap() = None;
                    }
                    if !validation.p0_p1.is_empty() {
                        let fixes: Vec<String> = validation.p0_p1.iter().map(finding_line).collect();
                        *self.inner.pending.lock().unwrap() = Some(format!(
                            "Independent review (AuditSpec) found {} P0/P1 finding(s):\n{}\n\nFix them and verify the fix before reporting the work as done.",
                            fixes.len(),
                            fixes.join("\n")
                        ));
                    }
                    return ToolOutput::ok(text);
                }
                Err(e) => last_error = e,
            }
        }
        ToolOutput::err(format!("The reviewer did not return a valid report: {last_error}"))
    }
}

impl Plugin for Verify {
    fn name(&self) -> &str {
        "verify"
    }
    fn description(&self) -> &str {
        "AuditSpec: opt-in independent post-change review with mechanical validation (verify tool group)"
    }
    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(AuditSpecTool { inner: self.inner.clone() })]
    }
    fn session_start(&self, session: &Session) {
        let base = git(session.cwd, &["rev-parse", "HEAD"]);
        *self.inner.base.lock().unwrap() = base;
    }
    fn user_prompt(&self, _session: &Session, text: &mut String) -> Result<(), String> {
        *self.inner.request.lock().unwrap() = text.clone();
        *self.inner.pending.lock().unwrap() = None;
        *self.inner.rework_used.lock().unwrap() = false;
        Ok(())
    }
    fn before_request(&self, ctx: &Ctx, _messages: &mut Vec<Message>) -> bool {
        *self.inner.model.lock().unwrap() = ctx.model.to_string();
        false
    }
    fn turn_end(&self, _session: &Session, _messages: &[Message]) -> Option<String> {
        let pending = self.inner.pending.lock().unwrap().take();
        if pending.is_none() {
            return None;
        }
        let mut used = self.inner.rework_used.lock().unwrap();
        if *used {
            return None;
        }
        *used = true;
        pending
    }
}

use crate::llm::Message;

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct FakeRunner {
        results: HashMap<String, (Option<i32>, String)>,
    }

    impl Runner for FakeRunner {
        fn run(&self, command: &str, _timeout: Duration) -> Result<Ran, String> {
            self.results
                .get(command)
                .map(|(code, output)| Ran { code: *code, output: output.clone() })
                .ok_or_else(|| "command not found".to_string())
        }
    }

    fn runner(pairs: &[(&str, Option<i32>, &str)]) -> FakeRunner {
        FakeRunner { results: pairs.iter().map(|(c, code, out)| (c.to_string(), (*code, out.to_string()))).collect() }
    }

    fn base_report() -> Value {
        json!({
            "reading": {"goal": "add x", "deliverables": ["x"], "constraints": ["do not touch y"], "process": []},
            "checks": [{"statement": "x exists", "source": {"kind": "quote", "text": "add x"}, "status": "ALIGNED", "basis": "authority", "evidence": {"quote": "add x"}}],
            "not_checked": [],
            "findings": [],
            "targeted_tests": [{"file": "tests/x.rs", "command": "cargo test x", "outcome": "pass", "failed": 0}],
            "notes": []
        })
    }

    #[test]
    fn a_quote_must_appear_verbatim_and_targeted_tests_are_reconciled() {
        let r = runner(&[("cargo test x", Some(0), "ok")]);
        let mut report = base_report();
        report["checks"][0]["source"]["text"] = json!("something the user never said");
        let v = validate_report(&report, "please add x to the parser", &["src/x.rs".into()], "abc123", &r);
        assert_eq!(v.report["checks"][0]["source"]["kind"], "inferred");
        assert!(v.report["checks"][0]["advisory"].as_bool().unwrap_or(false));
        assert!(v.warnings.iter().any(|w| w.contains("quote source")));
        assert!(v.p0_p1.is_empty());

        // A targeted test that claims pass but exits non-zero is flagged and becomes a required blocker.
        let r = runner(&[("cargo test x", Some(101), "test failed")]);
        let v = validate_report(&base_report(), "add x", &["src/x.rs".into()], "abc123", &r);
        assert!(v.warnings.iter().any(|w| w.contains("claimed pass")), "{:?}", v.warnings);
        assert!(v.report["targeted_tests"][0]["mismatched"].as_bool().unwrap_or(false));
        assert_eq!(v.p0_p1.len(), 1, "the observed failure is a blocker whatever the claim");
    }

    #[test]
    fn a_failing_targeted_test_synthesizes_a_required_p1_finding() {
        let r = runner(&[("cargo test x", Some(101), "1 failed")]);
        let mut report = base_report();
        report["targeted_tests"][0]["outcome"] = json!("fail");
        let v = validate_report(&report, "add x", &["src/x.rs".into()], "abc123", &r);
        assert_eq!(v.p0_p1.len(), 1, "{:?}", v.p0_p1);
        assert_eq!(v.p0_p1[0]["required"], true);
        assert_eq!(v.p0_p1[0]["priority"], "P1");
        assert_eq!(v.p0_p1[0]["evidence"]["command"], "cargo test x");
    }

    #[test]
    fn witness_output_is_matched_and_mismatch_downgrades() {
        let r = runner(&[("cargo test --lib", Some(0), "running 3 tests\n3 passed\n")]);
        let mut report = base_report();
        report["findings"] = json!([
            {"class": "DEFECT", "title": "bad", "where": "src/x.rs:1", "why": "wrong", "basis": "witness",
             "evidence": {"command": "cargo test --lib", "observed": "3 passed"}, "trigger": "run the test"},
            {"class": "DEFECT", "title": "fabricated", "where": "src/x.rs:2", "why": "wrong", "basis": "witness",
             "evidence": {"command": "cargo test --lib", "observed": "99 passed"}, "trigger": "run the test"}
        ]);
        let v = validate_report(&report, "add x", &["src/x.rs".into()], "abc123", &r);
        assert_eq!(v.p0_p1.len(), 1, "{:?}", v.p0_p1);
        assert_eq!(v.p0_p1[0]["title"], "bad");
        let downgraded = v.report["findings"].as_array().unwrap().iter().find(|f| f["title"] == "fabricated").unwrap();
        assert_eq!(downgraded["basis"], "reasoning");
        assert_eq!(downgraded["priority"], "P2");
        assert!(v.warnings.iter().any(|w| w.contains("did not match")));
    }

    #[test]
    fn authority_must_lie_outside_the_change_set() {
        assert!(authority_outside_change("docs/spec.md:10", &["src/x.rs".into()], "abc"));
        assert!(!authority_outside_change("src/x.rs:10", &["src/x.rs".into()], "abc"));
        assert!(authority_outside_change("git show abc:src/x.rs", &["src/x.rs".into()], "abc"));
        assert!(!authority_outside_change("git show HEAD:src/x.rs", &["src/x.rs".into()], "abc"), "another ref is not the base");
        assert!(!authority_outside_change("git show abc", &["src/x.rs".into()], "abc"), "no path");
        assert!(!authority_outside_change("", &["src/x.rs".into()], "abc"));
        let r = runner(&[("cargo test x", Some(0), "ok")]);
        let mut report = base_report();
        report["findings"] = json!([{"class": "DEFECT", "title": "self-cited", "where": "src/x.rs:1", "why": "wrong",
            "basis": "authority", "evidence": {"ref": "src/x.rs:1"}, "trigger": "input"}]);
        let v = validate_report(&report, "add x", &["src/x.rs".into()], "abc", &r);
        assert!(v.p0_p1.is_empty(), "self-citation is advisory only");
        assert!(v.warnings.iter().any(|w| w.contains("outside the change set")));
    }

    #[test]
    fn commands_are_checked_for_shell_operators_and_an_allowed_program() {
        assert!(preserves_exit_code("cargo test x"));
        assert!(!preserves_exit_code("cargo test x | tail"));
        assert!(!preserves_exit_code("cargo test x || true"));
        assert!(!preserves_exit_code("cargo test x; true"));
        assert!(command_allowed("cargo test x"));
        assert!(command_allowed("git diff --stat"));
        assert!(!command_allowed("rm -rf /"));
        assert!(!command_allowed("sh -c 'cargo test'"));
        assert!(!command_allowed("cargo test x && rm -rf /"));
    }

    #[test]
    fn a_timed_out_targeted_test_is_unknown_not_a_false_blocker() {
        let r = runner(&[("cargo test x", None, "")]);
        let mut report = base_report();
        report["targeted_tests"][0]["outcome"] = json!("fail");
        let v = validate_report(&report, "add x", &["src/x.rs".into()], "abc123", &r);
        assert!(v.p0_p1.is_empty(), "a killed run is not a confirmed failure");
        assert!(v.report["targeted_tests"][0]["mismatched"].as_bool().unwrap_or(false));
    }

    #[test]
    fn missing_tests_need_an_explanation_in_not_checked() {
        let r = runner(&[]);
        let mut report = base_report();
        report["targeted_tests"] = json!([]);
        let v = validate_report(&report, "add x", &["src/x.rs".into()], "abc", &r);
        assert!(v.warnings.iter().any(|w| w.contains("not_checked")));
        report["not_checked"] = json!(["no tests could be located in this repository"]);
        let v = validate_report(&report, "add x", &["src/x.rs".into()], "abc", &r);
        assert!(!v.warnings.iter().any(|w| w.contains("not_checked")));
    }

    #[test]
    fn report_parsing_accepts_fences_and_digest_mentions_findings_and_path() {
        let parsed = parse_report("Here is the report:\n```json\n{\"reading\":{\"goal\":\"g\"},\"findings\":[]}\n```\n").unwrap();
        assert_eq!(parsed["reading"]["goal"], "g");
        let r = runner(&[("cargo test x", Some(0), "ok")]);
        let v = validate_report(&base_report(), "add x", &[], "abc", &r);
        let text = digest(&v, Path::new("/tmp/report.json"));
        assert!(text.contains("no P0/P1 blockers"));
        assert!(text.contains("/tmp/report.json"));
    }
}
