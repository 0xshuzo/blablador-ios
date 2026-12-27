//! Opt-in sandboxed JavaScript execution: the `run_code` tool in the `codemode` tool group.
//!
//! The snippet runs in a fresh temporary directory with Node's permission model: filesystem reads and writes are
//! limited to that directory, child processes and workers are refused, and the common network globals are removed
//! by a prelude. It runs with a timeout (default 10 s, max 60 s), its output is capped, and the directory is
//! removed afterwards. Node is required; without it the tool says so.

use crate::plugin::{Kind, Plugin, Tool, ToolCtx, ToolOutput};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Output kept from one run; the rest is cut with a note.
pub const MAX_OUTPUT: usize = 20_000;
/// Default and maximum wall-clock time for one snippet.
pub const DEFAULT_TIMEOUT: u64 = 10;
pub const MAX_TIMEOUT: u64 = 60;

const PRELUDE: &str = "// Sandbox prelude: network globals removed and process spawning refused by the permission model.\n\
for (const name of ['fetch', 'WebSocket', 'EventSource', 'XMLHttpRequest']) {\n\
  try { globalThis[name] = undefined; } catch {}\n\
}\n";

/// The Node command line for a snippet directory: permission model scoped to that directory.
pub fn node_args(dir: &Path, script: &Path) -> Vec<String> {
    let dir = dir.display().to_string();
    vec![
        "--permission".into(),
        format!("--allow-fs-read={dir}"),
        format!("--allow-fs-write={dir}"),
        "--no-warnings".into(),
        script.display().to_string(),
    ]
}

/// Keeps at most `MAX_OUTPUT` characters of a run's output.
pub fn cap_output(text: &str) -> String {
    if text.chars().count() <= MAX_OUTPUT {
        return text.to_string();
    }
    let kept: String = text.chars().take(MAX_OUTPUT).collect();
    format!("{kept}\n[output cut at {MAX_OUTPUT} characters]")
}

fn timeout_seconds(args: &Value) -> u64 {
    args["timeout"].as_u64().unwrap_or(DEFAULT_TIMEOUT).clamp(1, MAX_TIMEOUT)
}

pub struct RunCode;

impl Tool for RunCode {
    fn name(&self) -> &str {
        "run_code"
    }
    fn description(&self) -> &str {
        "Run a short JavaScript (ES module) snippet in a sandboxed temporary directory and return what it printed. \
         Node's permission model allows filesystem access only inside that directory and refuses child processes; \
         fetch/WebSocket globals are removed. Default timeout 10 s (max 60). Use it for calculations, data transforms \
         or checking a snippet; not for installing packages or touching the project."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {
            "code": {"type": "string", "description": "JavaScript (ES module) source to run"},
            "timeout": {"type": "integer", "description": "Seconds, default 10, max 60"}
        }, "required": ["code"]})
    }
    fn kind(&self, _: &Value) -> Kind {
        Kind::Exec
    }
    fn subject(&self, args: &Value) -> Option<String> {
        args["code"].as_str().map(|c| crate::util::clip(c.lines().next().unwrap_or(c), 80).to_string())
    }
    fn run(&self, args: &Value, _ctx: &ToolCtx) -> ToolOutput {
        let Some(code) = args["code"].as_str().filter(|c| !c.trim().is_empty()) else { return ToolOutput::err("Give the code to run.") };
        let raw = std::env::temp_dir().join(format!("bla-codemode-{}", crate::util::random_hex(10)));
        if let Err(e) = std::fs::create_dir_all(&raw) {
            return ToolOutput::err(format!("Could not create a sandbox folder: {e}"));
        }
        let dir = std::fs::canonicalize(&raw).unwrap_or_else(|_| raw.clone());
        let script = dir.join("main.mjs");
        if let Err(e) = std::fs::write(&script, format!("{PRELUDE}{code}\n")) {
            let _ = std::fs::remove_dir_all(&raw);
            return ToolOutput::err(format!("Could not write the snippet: {e}"));
        }
        let mut cmd = std::process::Command::new("node");
        cmd.args(node_args(&dir, &script)).current_dir(&dir);
        let cancel = AtomicBool::new(false);
        let seconds = timeout_seconds(args);
        let outcome = crate::util::run(cmd, b"", Duration::from_secs(seconds), &cancel);
        let _ = std::fs::remove_dir_all(&raw);
        let done = match outcome {
            Ok(done) => done,
            Err(e) => return ToolOutput::err(format!("Could not run node: {e}. Is Node.js installed and on PATH?")),
        };
        let mut text = String::from_utf8_lossy(&done.stdout).to_string();
        let err = String::from_utf8_lossy(&done.stderr);
        if !err.trim().is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&err);
        }
        let text = cap_output(text.trim_end());
        if done.timed_out {
            return ToolOutput::err(format!("{text}\n[stopped after {seconds} s]").trim_start().to_string());
        }
        match done.code {
            Some(0) => ToolOutput::ok(if text.is_empty() { "(no output)".into() } else { text }),
            Some(code) => ToolOutput::err(format!("{text}\n[exit code {code}]").trim_start().to_string()),
            None => ToolOutput::err(format!("{text}\n[stopped]").trim_start().to_string()),
        }
    }
}

use std::sync::atomic::AtomicBool;

pub struct Codemode;

impl Plugin for Codemode {
    fn name(&self) -> &str {
        "codemode"
    }
    fn description(&self) -> &str {
        "run_code: sandboxed JavaScript execution in a temporary directory (codemode tool group)"
    }
    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(RunCode)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn node_arguments_scope_the_permission_model_to_the_directory() {
        let dir = Path::new("/tmp/sandbox");
        let args = node_args(dir, &dir.join("main.mjs"));
        assert_eq!(args[0], "--permission");
        assert!(args.contains(&"--allow-fs-read=/tmp/sandbox".to_string()));
        assert!(args.contains(&"--allow-fs-write=/tmp/sandbox".to_string()));
        assert_eq!(args.last().unwrap(), "/tmp/sandbox/main.mjs");
        assert_eq!(timeout_seconds(&json!({})), 10);
        assert_eq!(timeout_seconds(&json!({"timeout": 999})), 60);
        assert_eq!(timeout_seconds(&json!({"timeout": 0})), 1);
        let long = "x".repeat(MAX_OUTPUT + 10);
        let cut = cap_output(&long);
        assert!(cut.ends_with(&format!("[output cut at {MAX_OUTPUT} characters]")));
        assert_eq!(cap_output("short"), "short");
    }

    #[test]
    fn a_snippet_runs_and_cannot_read_outside_its_directory() {
        // Skipped where Node is not installed (as on a bare build machine).
        if std::process::Command::new("node").arg("--version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_err() {
            return;
        }
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: Path::new("/tmp"), cancel: &cancel };
        let out = RunCode.run(&json!({"code": "console.log(6 * 7)"}), &ctx);
        assert!(!out.is_error, "{}", out.content);
        assert_eq!(out.content.trim(), "42");
        let denied = RunCode.run(&json!({"code": "import fs from 'node:fs'; try { fs.readFileSync('/etc/passwd'); console.log('LEAK'); } catch (e) { console.log(e.code); }"}), &ctx);
        assert!(!denied.is_error, "{}", denied.content);
        assert!(denied.content.contains("ERR_ACCESS_DENIED"), "{}", denied.content);
        assert!(!denied.content.contains("LEAK"));
    }
}
