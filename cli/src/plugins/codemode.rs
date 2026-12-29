//! Opt-in restricted JavaScript execution: the `run_code` tool in the `codemode` tool group.
//!
//! The snippet runs in a fresh temporary directory with Node's permission model: filesystem reads and writes are
//! limited to that directory and child processes and workers are refused. Network access is NOT blocked by Node's
//! permission model; the prelude only removes the common globals (fetch/WebSocket) as a best-effort speed bump.
//! It runs with a timeout (default 10 s, max 60 s), its output is capped while reading, and the directory is removed
//! afterwards. Node is required; without it the tool says so.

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
        "Run a short JavaScript (ES module) snippet in a fresh temporary directory and return what it printed. Node's \
         permission model limits filesystem access to that directory and refuses child processes; network access is NOT \
         blocked (only the common fetch/WebSocket globals are removed as a best effort). Default timeout 10 s (max 60). \
         Use it for calculations, data transforms or checking a snippet; not for installing packages or touching the project."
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
    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        let Some(code) = args["code"].as_str().filter(|c| !c.trim().is_empty()) else { return ToolOutput::err("Give the code to run.") };
        let raw = std::env::temp_dir().join(format!("bla-codemode-{}", crate::util::random_hex(10)));
        if let Err(e) = std::fs::create_dir_all(&raw) {
            return ToolOutput::err(format!("Could not create a sandbox folder: {e}"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&raw, std::fs::Permissions::from_mode(0o700));
        }
        let dir = std::fs::canonicalize(&raw).unwrap_or_else(|_| raw.clone());
        let script = dir.join("main.mjs");
        {
            #[cfg(unix)]
            use std::os::unix::fs::OpenOptionsExt;
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            options.mode(0o600);
            match options.open(&script).and_then(|mut f| std::io::Write::write_all(&mut f, format!("{PRELUDE}{code}\n").as_bytes())) {
                Ok(()) => {}
                Err(e) => {
                    let _ = std::fs::remove_dir_all(&raw);
                    return ToolOutput::err(format!("Could not write the snippet: {e}"));
                }
            }
        }
        let mut cmd = std::process::Command::new("node");
        // Minimal environment: no API keys, tokens or identity variables from bla's own environment.
        cmd.env_clear();
        if let Ok(path) = std::env::var("PATH") {
            cmd.env("PATH", path);
        }
        cmd.env("HOME", &dir).env("TMPDIR", &dir);
        cmd.args(node_args(&dir, &script)).current_dir(&dir);
        let seconds = timeout_seconds(args);
        let outcome = run_capped(cmd, Duration::from_secs(seconds), ctx.cancel, MAX_OUTPUT);
        let _ = std::fs::remove_dir_all(&raw);
        let (code, timed_out, text, overflow) = match outcome {
            Ok(done) => done,
            Err(e) => return ToolOutput::err(format!("Could not run node: {e}. Is Node.js installed and on PATH?")),
        };
        let trimmed = text.trim_end();
        let text = if overflow || trimmed.chars().count() > MAX_OUTPUT {
            format!("{}\n[output cut at {MAX_OUTPUT} characters]", trimmed.chars().take(MAX_OUTPUT).collect::<String>())
        } else {
            trimmed.to_string()
        };
        if timed_out {
            return ToolOutput::err(format!("{text}\n[stopped after {seconds} s]").trim_start().to_string());
        }
        match code {
            Some(0) => ToolOutput::ok(if text.is_empty() { "(no output)".into() } else { text }),
            Some(code) => ToolOutput::err(format!("{text}\n[exit code {code}]").trim_start().to_string()),
            None => ToolOutput::err(format!("{text}\n[stopped]").trim_start().to_string()),
        }
    }
}

/// Runs a child with piped output while keeping at most `cap` bytes in memory (the rest is drained and dropped),
/// stopping it on timeout or cancellation. Returns (exit code, timed out, combined output).
fn run_capped(mut cmd: std::process::Command, timeout: Duration, cancel: &AtomicBool, cap: usize) -> Result<(Option<i32>, bool, String, bool), String> {
    use std::io::Read;
    use std::sync::atomic::Ordering;
    cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped()).stdin(std::process::Stdio::null());
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let byte_cap = cap.saturating_mul(4);
    let overflow = std::sync::Arc::new(AtomicBool::new(false));
    let read_capped = |stream: Option<Box<dyn Read + Send>>, overflow: std::sync::Arc<AtomicBool>| -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut kept = Vec::new();
            if let Some(mut stream) = stream {
                let mut buf = [0u8; 8192];
                while let Ok(n) = stream.read(&mut buf) {
                    if n == 0 {
                        break;
                    }
                    if kept.len() < byte_cap {
                        let take = (byte_cap - kept.len()).min(n);
                        kept.extend_from_slice(&buf[..take]);
                        if take < n {
                            overflow.store(true, Ordering::Relaxed);
                        }
                    } else {
                        overflow.store(true, Ordering::Relaxed);
                    }
                    // Drain the rest so the child never blocks on a full pipe.
                }
            }
            kept
        })
    };
    // Store up to 4 bytes per allowed character, so multibyte output is cut by characters later, not mid-sequence.
    let out = read_capped(child.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>), overflow.clone());
    let err = read_capped(child.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>), overflow.clone());
    let started = std::time::Instant::now();
    let mut timed_out = false;
    let code = loop {
        if let Ok(Some(status)) = child.try_wait() {
            break status.code();
        }
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            let _ = child.kill();
            break None;
        }
        if started.elapsed() >= timeout {
            timed_out = true;
            let _ = child.kill();
            break None;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    let _ = child.wait();
    let mut text = String::from_utf8_lossy(&out.join().unwrap_or_default()).to_string();
    let err_text = String::from_utf8_lossy(&err.join().unwrap_or_default()).to_string();
    if !err_text.trim().is_empty() {
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(&err_text);
    }
    Ok((code, timed_out, text, overflow.load(Ordering::Relaxed)))
}

use std::sync::atomic::AtomicBool;

pub struct Codemode;

impl Plugin for Codemode {
    fn name(&self) -> &str {
        "codemode"
    }
    fn description(&self) -> &str {
        "run_code: restricted JavaScript execution in a temporary directory (codemode tool group; filesystem and child processes limited, network not blocked)"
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
        assert_eq!(args.last().unwrap(), &dir.join("main.mjs").to_string_lossy().to_string());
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
        // Skipped where Node is not installed (as on a bare build machine), and on Windows where the CI runners'
        // Node crashes in its permission runtime (ncrypto CSPRNG) before running the snippet.
        if cfg!(windows) {
            return;
        }
        let node = |args: &[&str]| {
            std::process::Command::new("node").args(args).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success())
        };
        if !node(&["--version"]) || !node(&["--permission", "-e", "console.log(1)"]) {
            return;
        }
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: Path::new("/tmp"), root: Path::new("/tmp"), cancel: &cancel, interactive: false };
        let out = RunCode.run(&json!({"code": "console.log(6 * 7)"}), &ctx);
        assert!(!out.is_error, "{}", out.content);
        assert_eq!(out.content.trim(), "42");
        let denied = RunCode.run(&json!({"code": "import fs from 'node:fs'; try { fs.readFileSync('/etc/passwd'); console.log('LEAK'); } catch (e) { console.log(e.code); }"}), &ctx);
        assert!(!denied.is_error, "{}", denied.content);
        assert!(denied.content.contains("ERR_ACCESS_DENIED"), "{}", denied.content);
        assert!(!denied.content.contains("LEAK"));
    }
}
