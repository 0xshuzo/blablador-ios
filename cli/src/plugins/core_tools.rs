//! The tools every session starts with: read, write and edit come from the shared engine; bash and its background
//! jobs are bla's own, since they go through bla's job table.

pub use blablador_engine::files::{forget_outputs, shorten, Edit, Read, Seen, Write};
#[cfg(test)]
use blablador_engine::files::{apply_edits, diff, Change};
use blablador_engine::files::{BASH_BYTES, BASH_LINES};
use blablador_engine::place::{Here, Place};
use crate::jobs;
use crate::plugin::{Kind, Plugin, Tool, ToolCtx, ToolOutput};
use crate::util;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

/// At start: removes folders an earlier bla left behind, once a day old and their process gone.
pub fn clear_old_outputs() {
    blablador_engine::files::clear_old_outputs(crate::audit::alive);
}

/// The default limit for a foreground command, in seconds.
const DEFAULT_TIMEOUT: u64 = 600;
/// The largest delay a timer can take (about 24 days), so a huge explicit timeout cannot overflow.
const MAX_TIMEOUT: u64 = 2_147_483;

/// The timeout a bash call asks for: 600 s when omitted, and an explicit value is used as given (only capped
/// at the timer's own limit).
fn bash_timeout(args: &Value, default: u64) -> u64 {
    args["timeout"].as_u64().unwrap_or(default).clamp(1, MAX_TIMEOUT)
}

/// Whether the background-job limit is reached.
fn at_background_limit(running: usize) -> bool {
    running >= jobs::MAX_BACKGROUND
}

/// One POSIX shell argument, single-quoted with embedded quotes escaped.
fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// A plain-language reading of a non-zero exit code where the program has a well-known convention.
fn interpret_exit_code(command: &str, code: i32, out: &str) -> Option<&'static str> {
    if code != 1 {
        return None;
    }
    let program = command.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("");
    match program {
        // grep and test use exit 1 with no output; diff prints the differences when it exits 1.
        "grep" | "egrep" | "fgrep" | "rg" | "ag" => out.trim().is_empty().then_some("no matches found"),
        "diff" => Some("files differ"),
        "test" | "[" => out.trim().is_empty().then_some("condition is false"),
        _ => None,
    }
}

/// Commands, run where the project is.
pub struct Bash(pub Arc<dyn Place>);

impl Tool for Bash {
    fn name(&self) -> &str {
        "bash"
    }
    fn description(&self) -> &str {
        "Run a shell command in the working directory and get its output and exit code. On Unix a successful `cd` persists for later calls. Keep the working directory inside the project. Long output keeps its start and end (400 lines or 12 KB in all), and the whole of it is saved to a file whose path the result gives. In a chat, a command still running after 600 s goes on in the background and says here when it ends; give a timeout to have it stopped instead. In a script it is stopped after 600 s. Not for interactive programs. To find files or text use glob and grep, to see a file use read, not find, grep, cat or sed."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {
            "command": {"type": "string"},
            "timeout": {"type": "integer", "description": "Seconds after which the command is stopped. Left out, it is never stopped: after 600 it goes on in the background"},
            "run_in_background": {"type": "boolean", "description": "Start it and carry on without waiting. It becomes a background job: it says here when it ends, bash_output reads it meanwhile by job id, bash_kill stops it, and /jobs shows it."}
        }, "required": ["command"]})
    }
    fn kind(&self, _args: &Value) -> Kind {
        Kind::Exec
    }
    fn subject(&self, args: &Value) -> Option<String> {
        args["command"].as_str().map(String::from)
    }
    /// Runs it as a background job that this turn happens to wait for.
    ///
    /// Every running thing belongs in one table — agents, scripts, servers — and a command the model runs is
    /// only a job with someone waiting on it. Going through the table is what lets the screen show its output
    /// while it runs instead of a blank wait and then everything at once, and what lets the user push it into
    /// the background and get on with something else, with an id to come back by.
    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        run_command(self.0.as_ref(), args, ctx, DEFAULT_TIMEOUT)
    }
}

/// `patience`: the seconds a foreground command may take when the call names no timeout.
fn run_command(place: &dyn Place, args: &Value, ctx: &ToolCtx, patience: u64) -> ToolOutput {
    let Some(command) = args["command"].as_str().filter(|c| !c.trim().is_empty()) else { return ToolOutput::err("Give a command.") };
    let seconds = bash_timeout(args, patience);
    let background = args["run_in_background"].as_bool().unwrap_or(false);
    let explicit_timeout = args["timeout"].as_u64().map(|t| t.clamp(1, MAX_TIMEOUT));
    // Every new shell counts, foreground or background: a foreground command can leave a lingering process
    // group behind just as a background one can.
    if at_background_limit(crate::jobs::table().running_background_shells()) {
        return ToolOutput::err(format!(
            "At most {} shell jobs may run in the background at once; wait for one to end or stop one with bash_kill first.",
            jobs::MAX_BACKGROUND
        ));
    }
    let name = util::clip(command.trim().lines().next().unwrap_or(command), 30).to_string();
    // A successful foreground command leaves the session in the directory it ended in: on Unix the command
    // is wrapped so `pwd -P` is written only when it exits 0 (a failed `cd && false` moves nothing). The
    // capture lives in a private 0700 directory created exclusively, and writing it never changes the
    // command's exit status.
    let mut cwd_dir: Option<std::path::PathBuf> = None;
    let exec_command = if cfg!(unix) && !background {
        let dir = std::env::temp_dir().join(format!("bla-bash-cwd-{}", util::random_hex(12)));
        if std::fs::create_dir(&dir).is_err() {
            return ToolOutput::err("Could not create a private folder for the shell directory capture.");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        }
        let tmp = dir.join("cwd");
        cwd_dir = Some(dir);
        format!(
            "eval {}; __bla_status=$?; if [ $__bla_status -eq 0 ]; then pwd -P > {} 2>/dev/null || true; fi; exit $__bla_status",
            shell_quote(command),
            shell_quote(&tmp.display().to_string())
        )
    } else {
        command.to_string()
    };
    // At another place the wrapping is done there: here runs only what takes the command over.
    let away = place.command_line(command, ctx.cwd, cwd_dir.as_ref().map(|d| d.join("cwd")).as_deref());
    let (exec_command, start_in) = match &away {
        Some(line) => (line.as_str(), crate::ssh::here(ctx.cwd)),
        None => (exec_command.as_str(), ctx.cwd.to_path_buf()),
    };
    let id = match crate::jobs::table().start_shell_with(exec_command, command, Some(&name), &start_in) {
        Ok(id) => id,
        Err(e) => {
            if let Some(dir) = &cwd_dir {
                let _ = std::fs::remove_dir_all(dir);
            }
            return ToolOutput::err(e);
        }
    };
    // Watch this job's log cap independently of screen polling: a foreground command may block without any
    // draw, and a detached job may run without the TUI.
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        if !crate::jobs::table().job_running(id) {
            return;
        }
        crate::jobs::table().enforce_cap(id);
    });
    // Asked to be left running: hand back the job and carry on, without waiting at all.
    if background {
        if let Some(me) = crate::registry::self_id() {
            crate::jobs::table().notify(id, &me);
        }
        // A background job has no default timeout; an explicit one kills it (and its process group).
        if let Some(limit) = explicit_timeout {
            let started = std::time::Instant::now();
            std::thread::spawn(move || loop {
                std::thread::sleep(Duration::from_millis(250));
                if !crate::jobs::table().job_running(id) {
                    return;
                }
                if started.elapsed() >= Duration::from_secs(limit) {
                    let _ = crate::jobs::table().kill(id);
                    return;
                }
            });
        }
        let pid = crate::jobs::table().pid_of(id).map(|p| format!(" (pid {p})")).unwrap_or_default();
        return ToolOutput::ok(format!(
            "Started job {id}{pid}. It tells you here when it ends; bash_output (id {id}) reads it meanwhile, \
             bash_kill stops it."
        ));
    }
    crate::jobs::hold(id);
    let started = std::time::Instant::now();
    let outcome = loop {
        // Let go: the job carries on, nobody waits for it, and the id is how to find it again.
        if crate::jobs::detach_asked() {
            crate::jobs::note_detached();
            let pid = leave_running(id, cwd_dir.clone());
            return ToolOutput::ok(format!(
                "The user moved this to the background as job {id}{pid}. It is still running and will say here when \
                 it ends. Do not wait for it, do not poll it, and do not start anything to watch it — say what you \
                 have and stop, so the user can type. /jobs shows it; bash_kill with id {id} stops it."
            ));
        }
        match crate::jobs::table().finished(id) {
            Some(code) => break Some(code),
            None if ctx.cancel.load(std::sync::atomic::Ordering::Relaxed) => break None,
            // No limit was asked for, so nothing says this command should end now: a long build or test run is not
            // thrown away, it goes on in the background.
            None if ctx.interactive && explicit_timeout.is_none() && started.elapsed() > Duration::from_secs(seconds) => {
                let pid = leave_running(id, cwd_dir.clone());
                let so_far = crate::jobs::table().peek(id, usize::MAX).unwrap_or_default();
                return ToolOutput::ok(format!(
                    "{}\n[Still running after {seconds} s, so it went on in the background as job {id}{pid}. Nothing was stopped. It \
                     says here when it ends; bash_output (id {id}) reads it meanwhile, and bash_kill stops it if it hangs. Do \
                     something else that is useful until then, and do not start it again.]",
                    shorten(so_far.trim_end(), BASH_LINES, BASH_BYTES)
                ));
            }
            None if started.elapsed() > Duration::from_secs(seconds) => break None,
            None => std::thread::sleep(Duration::from_millis(60)),
        }
    };
    crate::jobs::release();
    let timed_out = outcome.is_none() && started.elapsed() > Duration::from_secs(seconds);
    let text = crate::jobs::table().peek(id, usize::MAX).unwrap_or_default();
    if outcome.is_none() {
        let _ = crate::jobs::table().kill(id);
    }
    let out = shorten(text.trim_end(), BASH_LINES, BASH_BYTES);
    // Read back the directory a successful foreground command ended in; a failure moves nothing.
    let new_cwd = cwd_dir.as_ref().and_then(|dir| {
        let read = if outcome == Some(Some(0)) {
            std::fs::read_to_string(dir.join("cwd")).ok().map(|t| std::path::PathBuf::from(t.trim())).filter(|p| away.is_some() || p.is_dir())
        } else {
            None
        };
        let _ = std::fs::remove_dir_all(dir);
        read
    });
    match outcome {
        Some(Some(0)) => {
            let mut output = ToolOutput::ok(if out.is_empty() { "(no output)".into() } else { out });
            output.cwd = new_cwd;
            output
        }
        Some(Some(code)) => {
            let hint = interpret_exit_code(command, code, &out).map(|h| format!(" ({h})")).unwrap_or_default();
            ToolOutput::err(format!("{out}\n[exit code {code}{hint}]").trim_start().to_string())
        }
        Some(None) => ToolOutput::err(format!("{out}\n[stopped]").trim_start().to_string()),
        None if timed_out => {
            let mut o = ToolOutput::err(format!("{out}\n[stopped after {seconds} s]").trim_start().to_string());
            o.timed_out = true;
            o
        }
        None => ToolOutput::err(format!("{out}\n[stopped by the user]").trim_start().to_string()),
    }
}

/// Lets go of a command somebody was waiting for: it says when it ends. Gives its pid, as the answer names it.
fn leave_running(id: usize, cwd_dir: Option<std::path::PathBuf>) -> String {
    crate::jobs::release();
    // The wrapped command still writes its directory file when it ends; remove it then.
    if let Some(dir) = cwd_dir {
        std::thread::spawn(move || {
            while crate::jobs::table().finished(id).is_none() {
                std::thread::sleep(Duration::from_millis(200));
            }
            let _ = std::fs::remove_dir_all(&dir);
        });
    }
    if let Some(me) = crate::registry::self_id() {
        crate::jobs::table().notify(id, &me);
    }
    crate::jobs::table().pid_of(id).map(|p| format!(" (pid {p})")).unwrap_or_default()
}

pub struct CoreTools {
    seen: Arc<Seen>,
    place: Arc<dyn Place>,
}

impl CoreTools {
    /// The tools for this computer.
    pub fn new() -> CoreTools {
        CoreTools::at(Arc::new(Here))
    }

    /// The tools for files and commands at `place`.
    pub fn at(place: Arc<dyn Place>) -> CoreTools {
        CoreTools { seen: Arc::new(Seen::at(place.clone())), place }
    }
}

impl Plugin for CoreTools {
    fn name(&self) -> &str {
        "core-tools"
    }
    fn description(&self) -> &str {
        "read, write, edit, bash (with bash_output and bash_kill for what it leaves running), glob and grep"
    }
    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![
            Arc::new(Read { seen: self.seen.clone() }),
            Arc::new(Write { seen: self.seen.clone() }),
            Arc::new(Edit { seen: self.seen.clone() }),
            Arc::new(Bash(self.place.clone())),
            Arc::new(Output),
            Arc::new(Kill),
            Arc::new(JobStatus),
            Arc::new(super::search::Glob(self.place.clone())),
            Arc::new(super::search::Grep(self.place.clone())),
        ]
    }
}

/// What you can see in /jobs, the model can read: everything this conversation has running or finished, and the progress
/// of one — an agent's last steps, a team's plan and board, an audit's findings so far. Results still come by themselves.
struct JobStatus;

impl Tool for JobStatus {
    fn name(&self) -> &str {
        "job_status"
    }
    fn description(&self) -> &str {
        "This conversation's background work. With no id: every job and agent, running or finished — commands, timers, \
         agents, teams, audits — with its id, kind and state. With an id (a job number, or an agent's id or name from \
         list_agents): its progress — an agent's last steps, a team's plan (each unit and its state) and latest board \
         posts, an audit's phase and findings so far, a command's last lines. Everything reports back by itself as a \
         message when it is done: read this to decide something or when the user asks, never in a loop to wait. \
         bash_kill with a job number stops any of them."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"id": {"type": "string", "description": "A job number, or an agent's id or name; leave out for the list"}}})
    }
    fn kind(&self, _: &Value) -> Kind {
        Kind::Read
    }
    fn run(&self, args: &Value, _: &ToolCtx) -> ToolOutput {
        let wanted = id_string(args);
        match wanted {
            None => ToolOutput::ok(job_list()),
            Some(id) => match job_progress(&id) {
                Ok(text) => ToolOutput::ok(text),
                Err(e) => ToolOutput::err(e),
            },
        }
    }
}

/// Every job of this process and every agent of this conversation, one line each.
fn job_list() -> String {
    let me = crate::registry::self_id().unwrap_or_default();
    let mut lines = Vec::new();
    let jobs = jobs::table().all();
    for j in &jobs {
        let state = if j.running { "running" } else { "finished" };
        let agent = j.agent.as_deref().map(|a| format!("  agent {a}")).unwrap_or_default();
        lines.push(format!("job {}  {}  {state}  {}s  {}  ({}){agent}", j.id, j.sort.label(), j.seconds, util::clip(&j.name, 60), util::clip(&j.status, 80)));
    }
    // Agents that are not a job of this process: a team's members, and agents idle between messages.
    for a in crate::registry::mine() {
        if a.id == me || jobs.iter().any(|j| j.agent.as_deref() == Some(a.id.as_str())) {
            continue;
        }
        let name = if a.name.trim().is_empty() { a.kind.label().to_string() } else { a.name.clone() };
        lines.push(format!("agent {}  @{name}  {}  {}  {}", a.id, a.kind.label(), a.state.label(), util::clip(&a.doing, 80)));
    }
    if lines.is_empty() {
        "Nothing is running or has run in this conversation.".into()
    } else {
        lines.join("\n")
    }
}

/// One job's or agent's progress, by what it is.
fn job_progress(id: &str) -> Result<String, String> {
    if let Some(n) = id.trim_start_matches('#').parse::<usize>().ok() {
        let j = jobs::table().all().into_iter().find(|j| j.id == n).ok_or(format!("There is no job {n}; job_status with no id lists them."))?;
        let agent_line = j.agent.as_deref().map(|a| format!("agent @{} ({a})\n", crate::registry::find(a).map(|x| if x.name.is_empty() { x.kind.label().to_string() } else { x.name }).unwrap_or_else(|| "agent".into()))).unwrap_or_default();
        let head = format!("job {}  {}  {}  {}s  {}\n{agent_line}", j.id, j.sort.label(), if j.running { "running" } else { "finished" }, j.seconds, j.name);
        let body = match j.sort {
            jobs::Sort::Agent => j.agent.as_deref().map(|a| crate::registry::steps_of(a, 30)).unwrap_or_default(),
            jobs::Sort::Audit => crate::audit::progress_of_mine().or_else(|| jobs::table().peek(n, 30)).unwrap_or_default(),
            // A team's is its plan and the latest of its board; a command's and a timer's, what it printed.
            _ => jobs::table().peek(n, if j.sort == jobs::Sort::Team { 80 } else { 30 }).unwrap_or_default(),
        };
        return Ok(format!("{head}\n{body}"));
    }
    let name = id.trim_start_matches('@');
    let a = crate::registry::mine()
        .into_iter()
        .find(|a| a.id == name || a.name == name)
        .ok_or(format!("No job or agent of this conversation is called {id}; job_status with no id lists them."))?;
    Ok(format!("agent {}  @{}  {}  {}\n{}", a.id, a.name, a.kind.label(), a.state.label(), crate::registry::steps_of(&a.id, 30)))
}

/// The first of `id`, `task_id` or `taskId` with a usable value, as a string.
fn id_string(args: &Value) -> Option<String> {
    ["id", "task_id", "taskId"].iter().find_map(|key| match args.get(*key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Some(Value::Number(n)) => Some(n.to_string()),
        _ => None,
    })
}

/// A background job's id, however the model spelled it.
fn id_arg(args: &Value) -> Option<usize> {
    let raw = id_string(args)?;
    if let Ok(id) = raw.trim_start_matches('#').parse::<usize>() {
        return Some(id);
    }
    crate::jobs::table().all().into_iter().find(|j| j.agent.as_deref() == Some(raw.trim())).map(|j| j.id)
}

/// Reads a background job. Here beside `bash` rather than in its own plugin: starting a command and seeing
/// what it wrote are one facility, and splitting them let an agent have the first without the second.
struct Output;
struct Kill;

impl Tool for Output {
    fn name(&self) -> &str {
        "bash_output"
    }
    fn description(&self) -> &str {
        "Read a background job's output: by default only what is new since the last read; with since_last false, the last 200 KB. Also says whether it is still running."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {
            "id": {"type": "integer"},
            "since_last": {"type": "boolean"}
        }, "required": ["id"]})
    }
    fn kind(&self, _args: &Value) -> Kind {
        Kind::Read
    }
    fn run(&self, args: &Value, _ctx: &ToolCtx) -> ToolOutput {
        let Some(id) = id_arg(args) else { return ToolOutput::err("Give the job's id.") };
        match jobs::table().output(id, args["since_last"].as_bool().unwrap_or(true)) {
            Ok(t) => ToolOutput::ok(t),
            Err(e) => ToolOutput::err(e),
        }
    }
}

impl Tool for Kill {
    fn name(&self) -> &str {
        "bash_kill"
    }
    fn description(&self) -> &str {
        "Stop a background job and everything it started."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"id": {"type": "integer"}}, "required": ["id"]})
    }
    fn kind(&self, _args: &Value) -> Kind {
        Kind::Exec
    }
    fn subject(&self, args: &Value) -> Option<String> {
        id_arg(args).map(|id| format!("kill job {id}"))
    }
    fn run(&self, args: &Value, _ctx: &ToolCtx) -> ToolOutput {
        let Some(id) = id_arg(args) else { return ToolOutput::err("Give the job's id.") };
        match jobs::table().kill(id) {
            Ok(t) => ToolOutput::ok(t),
            Err(e) => ToolOutput::err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    /// job_status lists what this conversation has running and reads one: a job's last lines, and an agent's steps with a
    /// streamed reply joined into one; an id that is nothing here is an error, not an empty answer.
    #[test]
    fn job_status_lists_and_reads_background_work() {
        let id = crate::jobs::table().start_work("print-twice", "two lines", None, crate::jobs::Sort::Shell, |_, say| {
            say("line one\n");
            say("line two\n");
            "done".into()
        });
        for _ in 0..100 {
            if crate::jobs::table().peek(id, 5).is_some_and(|t| t.contains("line two")) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let cwd = std::env::temp_dir();
        let ctx = ToolCtx { cwd: &cwd, root: &cwd, cancel: &cancel, interactive: false };
        let list = JobStatus.run(&json!({}), &ctx);
        assert!(list.content.contains(&format!("job {id}")) && list.content.contains("print-twice"), "{}", list.content);
        let one = JobStatus.run(&json!({"id": id.to_string()}), &ctx);
        assert!(one.content.contains("line one") && one.content.contains("line two"), "{}", one.content);
        assert!(JobStatus.run(&json!({"id": "nobody-here"}), &ctx).is_error);
        // An agent's log, read as steps.
        let agent = format!("steps-{}", crate::util::random_hex(6));
        std::fs::create_dir_all(crate::registry::agent_dir(&agent)).unwrap();
        std::fs::write(
            crate::registry::log_of(&agent),
            "{\"type\":\"wake\",\"prompt\":\"check the parser\"}\n{\"type\":\"text\",\"text\":\"Looking \"}\n{\"type\":\"text\",\"text\":\"now.\"}\n{\"type\":\"tool_start\",\"name\":\"grep\",\"summary\":\"parse\"}\n",
        )
        .unwrap();
        assert_eq!(crate::registry::steps_of(&agent, 10), "asked: check the parser\nsaid: Looking now.\ntool: grep parse");
        let _ = std::fs::remove_dir_all(crate::registry::agent_dir(&agent));
    }

    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::AtomicBool;

    fn temp() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("bla-tools-{}", util::random_hex(8)));
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    #[test]
    fn edits_need_unique_exact_text() {
        let c = |o: &str, n: &str| Change { old: o.into(), new: n.into(), all: false };
        let ok = |t: &str, e: &[Change]| apply_edits(t, e).map(|r| r.0);
        assert_eq!(ok("a b a", &[c("b", "c")]).unwrap(), "a c a");
        assert!(apply_edits("a b a", &[c("a", "x")]).unwrap_err().contains("2 times"));
        assert_eq!(ok("a b a", &[Change { all: true, ..c("a", "x") }]).unwrap(), "x b x");
        assert!(apply_edits("a b", &[c("z", "x")]).unwrap_err().contains("not found"));
        assert_eq!(ok("one two", &[c("one", "1"), c("two", "2")]).unwrap(), "1 2");
        let near = apply_edits("fn main() {\n    let total = count(items);\n}\n", &[c("let total = count(item_list);", "x")]).unwrap_err();
        assert!(near.contains("     2\t    let total = count(items);"), "{near}");
    }

    #[test]
    fn near_misses_match_one_place_and_say_how() {
        let c = |o: &str, n: &str| Change { old: o.into(), new: n.into(), all: false };
        let one = |t: &str, o: &str, n: &str| apply_edits(t, &[c(o, n)]);
        // Typographic quotes and dashes in old_text.
        let (t, notes) = one("say(\"it's 1-2\");\n", "say(\u{201C}it\u{2019}s 1\u{2013}2\u{201D});", "say(\"x\");").unwrap();
        assert_eq!(t, "say(\"x\");\n");
        assert!(notes[0].contains("typographic"), "{notes:?}");
        // Trailing whitespace in the file.
        let (t, notes) = one("a = 1;   \nb = 2;\n", "a = 1;\nb = 2;\n", "a = 3;\nb = 4;\n").unwrap();
        assert_eq!(t, "a = 3;\nb = 4;\n");
        assert!(notes[0].contains("trailing whitespace"), "{notes:?}");
        // Wrong indentation: the new text takes the file's.
        let (t, notes) =
            one("fn f() {\n        if x {\n            y();\n        }\n}\n", "    if x {\n        y();\n    }", "    if x {\n        z();\n    }").unwrap();
        assert_eq!(t, "fn f() {\n        if x {\n            z();\n        }\n}\n");
        assert!(notes[0].contains("indentation"), "{notes:?}");
        // Whitespace inside a line.
        let (t, notes) = one("let  total =   a + b;\n", "let total = a + b;", "let total = a - b;").unwrap();
        assert_eq!(t, "let total = a - b;\n");
        assert!(notes[0].contains("collapsed"), "{notes:?}");
        // CRLF file, LF old_text: the line breaks stay CRLF.
        let (t, _) = one("a\r\nb\r\nc\r\n", "a\nb\n", "x\ny\n").unwrap();
        assert_eq!(t, "x\r\ny\r\nc\r\n");
        // CRLF file, old_text without a final break: the break after it stays CRLF.
        assert_eq!(one("a\r\nb\r\nc\r\n", "a\nb", "x\ny").unwrap().0, "x\r\ny\r\nc\r\n");
        assert_eq!(one("a = 1;\r\nb = 2;\r\n", "a = 1;   ", "a = 2;").unwrap().0, "a = 2;\r\nb = 2;\r\n");
        // Collapsed match keeps the file's indentation for every new line.
        assert_eq!(one("    x  = 1\n", "    x = 1", "    y = 2\n    z = 3").unwrap().0, "    y = 2\n    z = 3\n");
        // Collapsed match takes the line break old_text ended with, so it is not doubled.
        assert_eq!(one("let  total = a + b;\nlet y = 2;\n", "let total = a + b;\n", "let total = a - b;\n").unwrap().0, "let total = a - b;\nlet y = 2;\n");
        assert_eq!(one("let  x = 1;   \nz\n", "let x = 1;  \n", "let x = 2;\n").unwrap().0, "let x = 2;\nz\n");
        assert_eq!(one("let  x = 1;\r\nz\r\n", "let x = 1;\n", "let x = 2;\n").unwrap().0, "let x = 2;\r\nz\r\n");
        // Ambiguous after loosening: refused.
        let e = one("\tx = 1;\n  x = 1;\n", "    x = 1;\n", "y\n").unwrap_err();
        assert!(e.contains("2 places"), "{e}");
        // Already applied.
        let e = one("let total = sum(items);\n", "let total = count(items);", "let total = sum(items);").unwrap_err();
        assert!(e.contains("already in the file"), "{e}");
    }

    #[test]
    fn an_edit_shows_its_diff() {
        let before = (1..=20).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n") + "\n";
        let after = before.replace("line 5\n", "line five\n").replace("line 15\n", "");
        let d = diff(&before, &after);
        assert_eq!(d, "@@ -2,7 +2,7 @@\n line 2\n line 3\n line 4\n-line 5\n+line five\n line 6\n line 7\n line 8\n@@ -12,7 +12,6 @@\n line 12\n line 13\n line 14\n-line 15\n line 16\n line 17\n line 18");
        let dir = temp();
        std::fs::write(dir.join("f.txt"), &before).unwrap();
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: &dir, root: &dir, cancel: &cancel, interactive: false };
        let tools = CoreTools::new().tools();
        tools[0].run(&json!({"path": "f.txt"}), &ctx);
        let out = tools[2].run(&json!({"path": "f.txt", "old_text": "line 5\n", "new_text": "line five\n"}), &ctx);
        assert!(out.content.contains("-line 5\n+line five"), "{}", out.content);
        // Emptying a file: the new side starts at line 0.
        assert_eq!(diff("a\nb\n", ""), "@@ -1,2 +0,0 @@\n-a\n-b");
        assert_eq!(diff("", "a\n"), "@@ -0,0 +1,1 @@\n+a");
        // Only the final newline or the line endings change: the diff still shows it.
        assert_eq!(diff("a", "a\n"), "@@ -1,1 +1,1 @@\n-a\n\\ No newline at end of file\n+a");
        assert!(!diff("a\nb", "a\r\nb\r\n").is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_edit_after_a_formatter_needs_no_reread() {
        let dir = temp();
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: &dir, root: &dir, cancel: &cancel, interactive: false };
        let tools = CoreTools::new().tools();
        let (read, write, edit) = (&tools[0], &tools[1], &tools[2]);
        let f = dir.join("f.rs");
        std::fs::write(&f, "fn a() {}\nfn b() {}\n").unwrap();
        read.run(&json!({"path": "f.rs"}), &ctx);
        // Rewritten with the same content (a formatter with nothing to do): a later mtime, no change.
        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&f, "fn a() {}\nfn b() {}\n").unwrap();
        let out = edit.run(&json!({"path": "f.rs", "old_text": "fn a() {}", "new_text": "fn a() { 1 }"}), &ctx);
        assert!(!out.is_error && !out.content.contains("changed on disk"), "{}", out.content);
        // Changed elsewhere: old_text still matches, so the edit goes ahead and says so.
        std::fs::write(&f, "// formatted\nfn a() { 1 }\nfn b() {}\n").unwrap();
        let out = edit.run(&json!({"path": "f.rs", "old_text": "fn b() {}", "new_text": "fn b() { 2 }"}), &ctx);
        assert!(!out.is_error && out.content.contains("had changed on disk"), "{}", out.content);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "// formatted\nfn a() { 1 }\nfn b() { 2 }\n");
        // That edit didn't show the rest of the file, so a whole-file write still needs a read; edits still work.
        assert!(write.run(&json!({"path": "f.rs", "content": "fn a() { 1 }\nfn b() { 2 }\n"}), &ctx).is_error);
        assert!(!edit.run(&json!({"path": "f.rs", "old_text": "fn a() { 1 }", "new_text": "fn a() { 3 }"}), &ctx).is_error);
        // The region itself changed: refused.
        std::fs::write(&f, "fn c() {}\n").unwrap();
        let out = edit.run(&json!({"path": "f.rs", "old_text": "fn b() { 2 }", "new_text": "x"}), &ctx);
        assert!(out.is_error && out.content.contains("changed on disk"), "{}", out.content);
        // A whole-file write still needs a fresh read.
        assert!(write.run(&json!({"path": "f.rs", "content": "y"}), &ctx).is_error);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn read_before_write_and_edit() {
        let dir = temp();
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: &dir, root: &dir, cancel: &cancel, interactive: false };
        let plugin = CoreTools::new();
        let tools = plugin.tools();
        let (read, write, edit) = (&tools[0], &tools[1], &tools[2]);
        let created = write.run(&json!({"path": "a/b.txt", "content": "hello\nworld\n"}), &ctx);
        assert!(!created.is_error, "{}", created.content);
        std::fs::write(dir.join("other.txt"), "x").unwrap();
        assert!(edit.run(&json!({"path": "other.txt", "old_text": "x", "new_text": "y"}), &ctx).content.contains("haven't read"));
        assert!(!edit.run(&json!({"path": "a/b.txt", "old_text": "world", "new_text": "there"}), &ctx).is_error);
        assert_eq!(std::fs::read_to_string(dir.join("a/b.txt")).unwrap(), "hello\nthere\n");
        let out = read.run(&json!({"path": "a/b.txt", "offset": 2}), &ctx);
        assert_eq!(out.content, "     2\tthere\n");
        assert!(read.run(&json!({"path": "a"}), &ctx).content.contains("b.txt"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn background_limit_helper() {
        assert!(at_background_limit(jobs::MAX_BACKGROUND));
        assert!(!at_background_limit(jobs::MAX_BACKGROUND - 1));
    }

    #[cfg(unix)]
    #[test]
    fn a_background_job_with_an_explicit_timeout_is_stopped() {
        let cancel = AtomicBool::new(false);
        let dir = temp();
        let ctx = ToolCtx { cwd: &dir, root: &dir, cancel: &cancel, interactive: false };
        let started = Bash(Arc::new(Here)).run(&json!({"command": "sleep 5", "run_in_background": true, "timeout": 1}), &ctx);
        assert!(!started.is_error, "{}", started.content);
        let id: usize = started.content.split("Started job ").nth(1).and_then(|s| s.split_whitespace().next()).and_then(|s| s.parse().ok()).expect("job id in result");
        let deadline = std::time::Instant::now() + Duration::from_secs(4);
        while crate::jobs::table().job_running(id) && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert!(!crate::jobs::table().job_running(id), "the explicit timeout stopped the background job");
        let _ = crate::jobs::table().kill(id);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A slow command nobody set a limit for is kept: it used to be killed after ten minutes, with everything it had done.
    #[test]
    #[cfg(unix)]
    fn a_slow_command_goes_on_in_the_background_unless_a_limit_was_asked_for() {
        let dir = std::env::temp_dir();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let ctx = ToolCtx { cwd: &dir, root: &dir, cancel: &cancel, interactive: true };
        let out = run_command(&Here, &json!({"command": "echo begun; sleep 2; echo finished"}), &ctx, 1);
        assert!(!out.is_error && !out.timed_out && out.content.starts_with("begun\n"), "{}", out.content);
        let id: usize = out.content.split("as job ").nth(1).and_then(|r| r.split([' ', '.']).next()).and_then(|n| n.parse().ok()).expect("it names the job");
        while crate::jobs::table().finished(id).is_none() {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(crate::jobs::table().finished(id), Some(Some(0)), "it ran to its end");
        assert!(crate::jobs::table().peek(id, 1000).unwrap().contains("finished"));

        let limited = run_command(&Here, &json!({"command": "sleep 5", "timeout": 1}), &ctx, 600);
        assert!(limited.is_error && limited.timed_out && limited.content.contains("stopped after 1 s"), "{}", limited.content);
    }

    #[test]
    fn bash_output_and_exit_code() {
        // The commands are Unix shell; Windows runs cmd.
        if cfg!(windows) {
            return;
        }
        let dir = temp();
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: &dir, root: &dir, cancel: &cancel, interactive: false };
        // A pause between them: the two streams are read apart, so their order is only sure when they are not written at once.
        let ok = Bash(Arc::new(Here)).run(&json!({"command": "echo hi; sleep 0.3; echo oops >&2"}), &ctx);
        assert_eq!(ok.content, "hi\noops");
        let failed = Bash(Arc::new(Here)).run(&json!({"command": "exit 3"}), &ctx);
        assert!(failed.is_error && failed.content.contains("exit code 3"));
        std::env::set_var("BLABLADOR_API_KEY", "secret-test");
        let env = Bash(Arc::new(Here)).run(&json!({"command": "echo \"[$BLABLADOR_API_KEY]\""}), &ctx);
        assert_eq!(env.content, "[]");
        // Long output keeps its first and last lines, and the whole of it is in the file the result names.
        let long = Bash(Arc::new(Here)).run(&json!({"command": "seq 1 5000"}), &ctx);
        assert!(long.content.starts_with("1\n2\n") && long.content.contains("\n5000\n[Output cut"), "{}", util::clip(&long.content, 200));
        let saved = long.content.rsplit(" are in ").next().unwrap().split(": read").next().unwrap();
        assert_eq!(std::fs::read_to_string(saved).unwrap().lines().count(), 5000);
        let _ = std::fs::remove_file(saved);
        let slow = Bash(Arc::new(Here)).run(&json!({"command": "sleep 5", "timeout": 1}), &ctx);
        assert!(slow.content.contains("stopped after 1 s"));
        // A background job holding the pipes doesn't keep the call waiting.
        let started = std::time::Instant::now();
        let background = Bash(Arc::new(Here)).run(&json!({"command": "sleep 30 & echo started"}), &ctx);
        assert!(background.content.contains("started"), "{}", background.content);
        assert!(started.elapsed() < Duration::from_secs(5));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn bash_timeout_defaults_to_600_and_honours_explicit_values() {
        assert_eq!(bash_timeout(&json!({"command": "x"}), 600), 600);
        assert_eq!(bash_timeout(&json!({"command": "x", "timeout": 900}), 600), 900);
        assert_eq!(bash_timeout(&json!({"command": "x", "timeout": 0}), 600), 1);
        assert_eq!(bash_timeout(&json!({"command": "x", "timeout": u64::MAX}), 600), MAX_TIMEOUT);
    }

    #[cfg(unix)]
    #[test]
    fn a_successful_cd_moves_the_session_and_a_failed_command_moves_nothing() {
        let dir = temp();
        std::fs::create_dir(dir.join("sub")).unwrap();
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: &dir, root: &dir, cancel: &cancel, interactive: false };
        let moved = Bash(Arc::new(Here)).run(&json!({"command": "cd sub"}), &ctx);
        assert!(!moved.is_error);
        assert_eq!(moved.cwd.as_deref(), Some(dir.join("sub").as_path()), "cd is read back");
        let failed = Bash(Arc::new(Here)).run(&json!({"command": "cd .. && false"}), &ctx);
        assert!(failed.is_error);
        assert_eq!(failed.cwd, None, "a failed command leaves the cwd alone");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn common_exit_codes_are_interpreted() {
        assert_eq!(interpret_exit_code("grep foo file", 1, ""), Some("no matches found"));
        assert_eq!(interpret_exit_code("rg foo", 1, "some output"), None);
        assert_eq!(interpret_exit_code("diff a b", 1, ""), Some("files differ"));
        assert_eq!(interpret_exit_code("cargo test", 1, ""), None);
        assert_eq!(interpret_exit_code("grep foo file", 2, ""), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_signal_exit_is_reported_as_128_plus_the_signal() {
        let status = std::process::Command::new("sh").args(["-c", "kill -9 $$"]).status().unwrap();
        assert_eq!(util::exit_code_of(&status), Some(137));
    }
}
