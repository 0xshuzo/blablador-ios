//! The loop: ask the model, run the tools it calls, repeat until it answers without tools. One user message and
//! everything it leads to.
//!
//! The loop knows nothing of a terminal or a window. What the user sees goes through [Events]; the conversation, the
//! tools, the permission rules and everything around a request (compaction, mail, bookkeeping) come from the host
//! through [Harness].
//!
//! It carries what makes open models work as agents: a request lost on the way is sent again; a reply cut off at the
//! output limit is continued and a tool call in it never runs; an empty reply is asked for again once; tool calls the
//! server's parser missed are read from the text; every call gets an answer; reads run in parallel; the same call made
//! again and again is pointed out; and when the step budget is used up, one last request without tools says where
//! things stand.

use crate::calls::{calls_in_text, find_tool, parse_arguments};
use crate::llm::{Delta, Message, Provider, Request, ToolCall, Usage};
use crate::tool::{Decision, Kind, Tool, ToolCtx, ToolOutput};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// An answer to "may this tool call run?".
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Approval {
    Once,
    /// For the rest of the session (or whatever the host remembers it for).
    Always,
    No,
}

/// A question the model puts to the user.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Question {
    pub text: String,
    /// The answers to pick from; none when only words can answer it.
    pub options: Vec<String>,
    /// More than one may be picked.
    pub several: bool,
    /// What depends on the answer must not happen without it (it cannot be undone, or only the user can know).
    pub must_answer: bool,
}

/// What came of a question.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// The options picked, or the user's own words.
    Said(String),
    /// The user left it to the model.
    Yours,
    /// Nobody answered in time. The question stays open, and an answer arrives as a message.
    Later,
    /// There is nobody to ask here.
    Nobody,
}

/// What the user sees while a turn runs.
pub trait Events {
    fn text(&mut self, text: &str);
    fn thinking(&mut self, text: &str);
    /// The end of one model reply.
    fn end_reply(&mut self);
    fn tool_start(&mut self, name: &str, summary: &str);
    fn tool_end(&mut self, name: &str, output: &ToolOutput);
    fn approve(&mut self, name: &str, summary: &str, reason: &str) -> Approval;
    /// A question that is asked every time: yes or no, with no "Always" to offer or remember.
    fn approve_once(&mut self, name: &str, summary: &str, reason: &str) -> bool {
        !matches!(self.approve(name, summary, reason), Approval::No)
    }
    fn notice(&mut self, text: &str);
    fn usage(&mut self, _usage: &Usage) {}
    /// Messages the user typed to steer the answer while it runs; read between steps.
    fn steer(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// A reply that was streamed is being thrown away and asked for again (a degenerate reply). Hosts that can
    /// erase what they showed do; the rest leave it, and the notice that follows says why.
    fn discard_reply(&mut self) {}
    /// A new model reply is about to start streaming; hosts that track per-reply state reset it here.
    fn start_reply(&mut self) {}
    /// Puts a question to the user and waits, for as long as the host lets it hold up the work.
    fn ask_user(&mut self, _question: &Question) -> Answer {
        Answer::Nobody
    }
}

/// One model request's timing, for the host's speed and token bookkeeping.
pub struct RequestDone<'a> {
    pub usage: Option<&'a Usage>,
    /// Bytes sent: system prompt, messages and tool schemas.
    pub prompt_bytes: u64,
    /// Time to the first streamed word, if any came.
    pub first: Option<Duration>,
    /// Streaming time after the first word.
    pub streaming: Duration,
    /// Characters streamed, text, thinking and tool arguments together.
    pub chars: usize,
}

/// What the host supplies: the conversation, the tools and the rules around them.
pub trait Harness {
    fn messages(&self) -> &[Message];
    /// Adds a message to the conversation (and to whatever log the host keeps).
    fn push(&mut self, message: Message);
    fn tools(&self) -> &[Arc<dyn Tool>];
    /// The tool schemas for the next request, read at every step, so a group turned on mid-turn (`enable_tools`) is
    /// sent from the next step (#260). None: the turn's own `schemas`.
    fn schemas(&self) -> Option<Vec<Value>> {
        None
    }
    fn cwd(&self) -> &Path;
    /// The project root (fixed), separate from the shell's current directory.
    fn root(&self) -> &Path {
        self.cwd()
    }
    /// Moves the working directory for later calls (a bash `cd` that succeeded).
    fn set_cwd(&mut self, _cwd: std::path::PathBuf) {}
    /// Whether someone is at the keyboard (a chat), rather than a script, a helper or a one-shot run.
    fn interactive(&self) -> bool {
        false
    }
    /// How long a request may keep trying while this computer has no network ([offline]), after the quick tries. By
    /// default not at all.
    fn waits_offline(&self) -> Duration {
        Duration::ZERO
    }
    /// How long to wait before sending a refused request again, or None to end the turn with the error. For a server that
    /// says "not now" (a rate limit). `tries`: how often this request has been sent again for it already. By default never.
    fn waits_refused(&self, _error: &str, _tries: usize) -> Option<Duration> {
        None
    }
    /// Before each model request: mail to take in, compaction.
    fn before_request(&mut self) {}
    /// After each model request that answered.
    fn request_done(&mut self, _done: &RequestDone) {}
    /// When the model stops calling tools: Some(message) keeps the turn going with that message.
    fn turn_end(&mut self) -> Option<String> {
        None
    }
    /// A call the host answers itself, without a tool (ending voice mode). Checked before the tools.
    fn intercept(&mut self, _call: &ToolCall) -> Option<ToolOutput> {
        None
    }
    /// Judges a call, and may rewrite its arguments.
    fn pre_tool(&mut self, _tool: &dyn Tool, _args: &mut Value) -> Decision {
        Decision::Allow
    }
    /// A call that judged `Ask`: whether it may run. By default the user is asked each time.
    fn ask(&mut self, tool: &dyn Tool, args: &Value, reason: &str, events: &mut dyn Events) -> bool {
        if tool.always_asks(args) {
            return events.approve_once(tool.name(), &tool.summary(args), reason);
        }
        events.approve(tool.name(), &tool.summary(args), reason) != Approval::No
    }
    fn tool_started(&mut self, _tool: &dyn Tool, _args: &Value) {}
    /// Runs a call that runs alone (not in a batch of reads). The host may answer it itself, by putting a question
    /// to the user, say.
    fn run_one(&mut self, tool: &dyn Tool, args: &Value, ctx: &ToolCtx, _events: &mut dyn Events) -> ToolOutput {
        tool.run(args, ctx)
    }
    fn post_tool(&mut self, _tool: &dyn Tool, _args: &Value, _output: &mut ToolOutput) {}
    /// Whether to stop running the rest of a round's tools (something was moved to the background).
    fn stop_tools(&mut self) -> bool {
        false
    }
    /// After a round of tools: Some(notice) ends the turn there.
    fn after_tools(&mut self) -> Option<String> {
        None
    }
}

/// One turn's settings.
pub struct Turn<'a> {
    pub provider: &'a dyn Provider,
    pub model: &'a str,
    pub system: &'a str,
    pub effort: Option<&'a str>,
    /// Tool schemas sent with each request.
    pub schemas: &'a [Value],
    /// Model requests for this message.
    pub budget: usize,
    /// How many times a finished turn may be kept going (a cut-off reply, a host's `turn_end`).
    pub max_continuations: usize,
    pub cancel: &'a AtomicBool,
}

/// bla's default step budget, which the desktop app uses as well.
pub const MAX_STEPS: usize = 600;
/// How many times a finished turn may be kept going, so it can't loop forever.
pub const MAX_CONTINUATIONS: usize = 25;

/// What the model is told when its step budget is used up: the last request has no tools.
pub const LAST_STEP: &str = "This is your last step for this message: tools won't run. Reply with what you did, what's left, and what \
to do next. Don't apologise or start new work.";

/// What a tool call in a reply cut off at the output limit is answered with: it is not run.
pub const CUT_CALLS: &str = "Not run: your reply was cut off at the output limit, so this call's arguments may be incomplete. \
Make it again in smaller pieces: write a long file in parts, or with several edits.";

/// What the model is told when its text was cut off at the output limit.
pub const CUT_TEXT: &str = "Your reply was cut off at the output limit. Go on from exactly where it stopped, without repeating it.";

/// What the model is told after an empty reply.
pub const EMPTY_REPLY: &str = "Your reply was empty. Answer, or call a tool to go on.";

/// The same call, with the same arguments, this many times in one message: the model is told so.
const REPEAT_NOTE_AT: u32 = 3;
/// Once an identical call has produced the same output this many times, the next one is not run: the model is
/// told to use what it got or try something different. A successful edit or write resets the counts (progress).
const REPEAT_BLOCK_AT: u32 = 3;
/// How many times the same call may be blocked before the turn is ended (the fuse).
const REPEAT_BLOCK_MAX: u32 = 8;
/// Total runs of one call after which the model gets a stronger reminder (when the last three outputs match).
const REPEAT_RULE_B_AT: u32 = 8;
/// Total runs at which the reminder escalates further, independently of the earlier reminders.
const REPEAT_ESCALATE_AT: [u32; 2] = [32, 128];
/// How many reminders (streak, rule-b, timeout) may be injected into one turn.
const REPEAT_MAX_INJECTS: u32 = 4;
/// How many escalation reminders may be injected into one turn.
const REPEAT_MAX_ESCALATIONS: u32 = 2;
/// How many reflection notes after repeated blocks may be injected into one turn.
const REPEAT_MAX_REFLECTS: u32 = 2;
/// How many timed-out commands in one turn trigger a change-approach reminder.
const TIMEOUT_REPEAT_AT: u32 = 2;

/// How a call repeats across the turn: how many times in a row it gave the same output, its run total and recent
/// output fingerprints, and which reminders/blocks have already been spent on it.
#[derive(Debug, Default)]
struct RepeatState {
    count: u32,
    last_hash: Option<u64>,
    /// Consecutive same-output runs per exact canonical call; blocking uses this so a different command that
    /// shares the template is never blocked.
    exact: HashMap<String, (u32, Option<u64>)>,
    total: u32,
    recent: Vec<u64>,
    blocked: u32,
    streak_reminded: bool,
    rule_b_fired: bool,
    escalated: u32,
    reflected: bool,
}

/// All repeat state for one turn.
#[derive(Debug, Default)]
struct RepeatTracker {
    keys: HashMap<String, RepeatState>,
    injects: u32,
    escalations: u32,
    reflects: u32,
    timeouts: u32,
    timeout_reminded: bool,
    fuse: bool,
}

fn truthy(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
}

/// `BLA_REPEAT_GUARD=off` (or 0/false) turns the whole guard off.
fn repeat_guard_off(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false"))
}

fn repeat_guard_off_env() -> bool {
    repeat_guard_off(std::env::var("BLA_REPEAT_GUARD").ok().as_deref())
}

/// `BLA_REPEAT_GUARD_OBSERVE=1` logs what the guard would do and changes nothing.
fn repeat_observe_on(value: Option<&str>) -> bool {
    truthy(value)
}

fn repeat_observe() -> bool {
    repeat_observe_on(std::env::var("BLA_REPEAT_GUARD_OBSERVE").ok().as_deref())
}

/// Splits a shell command on unquoted whitespace, keeping quoted segments (with their quotes and spaces) inside
/// one token.
fn command_tokens(command: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for c in command.chars() {
        if escaped {
            cur.push(c);
            escaped = false;
            continue;
        }
        if c == '\\' && quote != Some('\'') {
            cur.push(c);
            escaped = true;
            continue;
        }
        match quote {
            Some(q) => {
                cur.push(c);
                if c == q {
                    quote = None;
                }
            }
            None => {
                if c == '\'' || c == '"' || c == '`' {
                    quote = Some(c);
                    cur.push(c);
                } else if c.is_whitespace() {
                    if !cur.is_empty() {
                        tokens.push(std::mem::take(&mut cur));
                    }
                } else {
                    cur.push(c);
                }
            }
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

fn has_quote(token: &str) -> bool {
    token.chars().any(|c| c == '\'' || c == '"' || c == '`')
}

/// Options that take a value for a known command; only these fold the pure number after them. A flag such as
/// `cat -n` or `grep -i` does not.
fn value_taking_option(command: &str, option: &str) -> bool {
    match command {
        "head" | "tail" => matches!(option, "-n" | "-c" | "--lines" | "--bytes"),
        "grep" | "egrep" | "fgrep" | "rg" => {
            matches!(option, "-m" | "-A" | "-B" | "-C" | "--max-count" | "--context" | "--after-context" | "--before-context")
        }
        "sort" => matches!(option, "-k" | "-t"),
        "cut" => matches!(option, "-f" | "-d" | "-b" | "-c"),
        "find" => matches!(option, "-maxdepth" | "-mindepth" | "-mtime" | "-mmin"),
        "kill" => matches!(option, "-s" | "-n"),
        "timeout" => true,
        _ => false,
    }
}

/// Folds volatile digits in a command so parameterised repeats count as the same call: `/tmp/build116.go` ->
/// `/tmp/build#.go`, `head -n 50` -> `head -n #`, `sleep 5` -> `sleep #`. Quoted tokens (including their spaces),
/// redirections, sed-style expressions and positional numbers are left alone, so distinct commands stay distinct.
pub fn templateize_command(command: &str) -> String {
    let tokens = command_tokens(command);
    if tokens.is_empty() {
        return String::new();
    }
    let cmd = tokens[0].rsplit('/').next().unwrap_or(&tokens[0]).to_string();
    let mut out: Vec<String> = Vec::with_capacity(tokens.len());
    for (i, token) in tokens.iter().enumerate() {
        if has_quote(token) {
            out.push(token.clone());
            continue;
        }
        let redirect = token.chars().any(|c| "><&;|".contains(c)) && token.chars().all(|c| c.is_ascii_digit() || "><&;|".contains(c));
        let has_digit = token.chars().any(|c| c.is_ascii_digit());
        if redirect || !has_digit {
            out.push(token.clone());
            continue;
        }
        if token.chars().all(|c| c.is_ascii_digit()) {
            let prev = if i > 0 { tokens[i - 1].as_str() } else { "" };
            let fold = prev == "sleep" || (prev.starts_with('-') && value_taking_option(&cmd, prev));
            out.push(if fold { "#".to_string() } else { token.clone() });
            continue;
        }
        // A sed-style expression (s/1/2/) is not a path: leave tokens containing '/' alone unless they start like a
        // path or have a segment with a file extension.
        let path_like = token.starts_with('/') || token.starts_with("./") || token.starts_with("../") || token.split('/').any(|seg| seg.contains('.'));
        if token.contains('/') && !path_like {
            out.push(token.clone());
            continue;
        }
        let mut folded = String::new();
        for c in token.chars() {
            if c.is_ascii_digit() {
                if !folded.ends_with('#') {
                    folded.push('#');
                }
            } else {
                folded.push(c);
            }
        }
        out.push(folded);
    }
    out.join(" ")
}

/// The key a call repeats under: bash by command template, read-only tools by tool and whitelisted arguments,
/// everything else by exact name and arguments.
fn call_key(call: &ToolCall) -> String {
    let tool = crate::calls::meant_tool(&call.name);
    match tool.as_str() {
        "bash" => {
            let args = crate::calls::parse_arguments(&call.arguments).unwrap_or_default();
            let command = args["command"].as_str().map(String::from).unwrap_or_else(|| call.arguments.clone());
            format!("bash\u{0}{}", templateize_command(&command))
        }
        "read" | "grep" | "glob" | "find" | "ls" => {
            let args = crate::calls::parse_arguments(&call.arguments).unwrap_or_default();
            let keys: &[&str] = match tool.as_str() {
                "read" => &["path", "file_path", "offset", "limit"],
                "grep" => &["pattern", "path", "glob", "output_mode", "ignore_case", "context", "multiline", "limit"],
                _ => &["pattern", "path", "limit"],
            };
            let mut parts: Vec<String> = Vec::new();
            for k in keys {
                let Some(v) = args.get(*k) else { continue };
                let name = if *k == "file_path" { "path" } else { *k };
                if name == "path" && parts.iter().any(|p| p.starts_with("path=")) {
                    continue;
                }
                parts.push(format!("{name}={v}"));
            }
            format!("readonly\u{0}{tool}\u{0}{}", parts.join("&"))
        }
        _ => {
            let canonical =
                crate::calls::parse_arguments(&call.arguments).map(|v| v.to_string()).unwrap_or_else(|_| call.arguments.split_whitespace().collect::<String>());
            format!("{}\u{0}{canonical}", call.name)
        }
    }
}

/// The exact canonical call (quoted command text kept, arguments canonical): blocking keys on this, so a
/// different concrete command that shares a template runs once and is never blocked as a repeat of another.
fn exact_call_key(call: &ToolCall) -> String {
    let tool = crate::calls::meant_tool(&call.name);
    if tool == "bash" {
        let args = crate::calls::parse_arguments(&call.arguments).unwrap_or_default();
        let command = args["command"].as_str().unwrap_or("");
        format!("bash\u{0}{}", command_tokens(command).join(" "))
    } else {
        let canonical =
            crate::calls::parse_arguments(&call.arguments).map(|v| v.to_string()).unwrap_or_else(|_| call.arguments.split_whitespace().collect::<String>());
        format!("{}\u{0}{canonical}", call.name)
    }
}

/// Commands whose repetition is ordinary inspection rather than a stuck loop: git status/log/diff/add/commit
/// (after splitting on shell separators, every part must be one of them). Not counted and never blocked.
fn repeat_exempt(call: &ToolCall) -> bool {
    if crate::calls::meant_tool(&call.name) != "bash" {
        return false;
    }
    let args = crate::calls::parse_arguments(&call.arguments).unwrap_or_default();
    let Some(command) = args["command"].as_str() else { return false };
    let mut parts = 0usize;
    for segment in command.split(['|', '&', ';', '\n']) {
        let s = segment.trim();
        if s.is_empty() {
            continue;
        }
        parts += 1;
        let ok = ["git status", "git log", "git diff", "git add", "git commit"].iter().any(|p| s == *p || s.starts_with(&format!("{p} ")));
        if !ok {
            return false;
        }
    }
    parts > 0
}

fn output_hash(text: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

fn repeat_note(times: u32) -> String {
    format!(
        "\n\n[You have made this exact call {times} times in this message. Use what it gave you, try something different, \
         or tell the user what is in the way.]"
    )
}

fn repeat_rule_b_note(times: u32) -> String {
    format!(
        "\n\n[You have made this exact call {times} times this turn and its output has not changed. This is not making \
         progress: use what it gave you, try something different, or tell the user what is in the way.]"
    )
}

fn repeat_escalation_note(times: u32) -> String {
    format!(
        "\n\n[You have made this exact call {times} times this turn. Stop repeating it: use what it gave you, try a \
         different approach, or tell the user what is in the way.]"
    )
}

/// How long to wait before each new try of a request lost on the way.
const RETRY_WAITS: [u64; 3] = [2, 5, 15];

/// Whether BLA_TIMING turns on the timing lines on stderr.
fn timing_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
}

fn timing_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| timing_on(std::env::var("BLA_TIMING").ok().as_deref()))
}

/// Writes one timing line to stderr when BLA_TIMING is on; silent otherwise.
fn timing(line: &str) {
    if timing_enabled() {
        eprintln!("[timing] {line}");
    }
}

/// A request that failed on the way rather than by the server's decision, and is worth sending again.
pub fn transient(error: &str) -> bool {
    if offline(error) {
        return true;
    }
    let e = error.to_ascii_lowercase();
    e.starts_with("the connection broke")
        || e.starts_with("http 502")
        || e.starts_with("http 503")
        || e.starts_with("http 504")
        || ["connection refused", "connection reset", "peer disconnected", "timed out", "timeout", "broken pipe", "unexpected eof"]
            .iter()
            .any(|w| e.contains(w))
}

/// Whether an error says this computer has no network: a laptop that just woke up, or left the Wi-Fi. Nothing reached a
/// server, so nothing is wrong with the request, and it can wait as long as the host likes.
pub fn offline(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    [
        "failed to lookup address",
        "name or service not known",
        "name resolution",
        "no such host",
        "network is unreachable",
        "network is down",
        "no route to host",
        "host is down",
        "unreachable network",
        "unreachable host",
    ]
    .iter()
    .any(|w| e.contains(w))
}

/// Seconds between tries once the quick ones are used up and there is still no network.
const OFFLINE_WAIT: u64 = 15;

/// Waits, unless stopped first. False when stopped.
fn wait_unless(cancel: &AtomicBool, wait: Duration) -> bool {
    let until = Instant::now() + wait;
    while Instant::now() < until {
        if cancel.load(Ordering::Relaxed) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    !cancel.load(Ordering::Relaxed)
}

/// Every tool call needs an answer, or the next request is invalid.
fn answer_unrun(host: &mut dyn Harness, calls: &[ToolCall], why: &str) {
    for call in calls {
        if !host.messages().iter().any(|m| m.tool_call_id.as_deref() == Some(&call.id)) {
            host.push(Message::tool(&call.id, why));
        }
    }
}

/// Adds what the user typed to steer the answer as their next message, all of it in one; true if there was
/// something.
fn take_steer(host: &mut dyn Harness, events: &mut dyn Events) -> bool {
    let steer = events.steer();
    if !steer.is_empty() {
        host.push(Message::user(steer.join("\n\n")));
    }
    !steer.is_empty()
}

/// Runs the turn for the user message already in the conversation. Err("cancelled") when stopped.
pub fn run(turn: &Turn, host: &mut dyn Harness, events: &mut dyn Events) -> Result<(), String> {
    let budget = turn.budget.max(1);
    let mut continuations = 0;
    let mut steps = 0;
    let mut last_step = false;
    let mut nudged = false;
    let mut repeats = RepeatTracker::default();
    let mut guard = crate::anomaly::Guard::new();
    let mut length_think_retries = 0usize;
    let mut length_think_off_used = 0usize;
    let mut thinking_off_next = false;
    loop {
        if turn.cancel.load(Ordering::Relaxed) {
            return Err("cancelled".to_string());
        }
        if last_step {
            events.notice(&format!("Stopped after {steps} steps. Say \"continue\" to go on."));
            return Ok(());
        }
        if steps == budget {
            // One more request, without tools, so the turn ends with where things stand instead of mid-air.
            last_step = true;
            host.push(Message::note(LAST_STEP));
        }
        steps += 1;
        host.before_request();
        let reply = {
            let fresh = if last_step { None } else { host.schemas() };
            let messages = host.messages();
            let tools: &[Value] = if last_step { &[] } else { fresh.as_deref().unwrap_or(turn.schemas) };
            let effort = if thinking_off_next { Some("off") } else { turn.effort };
            thinking_off_next = false;
            let request = Request { model: turn.model, system: turn.system, messages, tools, effort };
            let prompt_bytes = request.bytes(turn.provider.takes_reasoning(turn.model));
            let sent = Instant::now();
            let mut first: Option<Instant> = None;
            let mut chars = 0usize;
            // A request lost on the way — the connection dropped mid-answer, or a gateway answered 502, 503 or 504 —
            // is sent again rather than ending the turn. What the server refused (a 4xx, a rate limit) is not.
            let mut tries = 0;
            let patience = host.waits_offline();
            let mut lost: Option<Instant> = None;
            let mut refused = 0;
            events.start_reply();
            let reply = loop {
                let reply = {
                    let mut on = |delta: Delta| {
                        let t = match delta {
                            Delta::Text(t) | Delta::Thinking(t) => t,
                        };
                        if !t.is_empty() {
                            first.get_or_insert_with(Instant::now);
                        }
                        chars += t.chars().count();
                        match delta {
                            Delta::Text(t) => events.text(t),
                            Delta::Thinking(t) => events.thinking(t),
                        }
                    };
                    turn.provider.stream(&request, &mut on, turn.cancel)
                };
                let again = match &reply {
                    Err(e) if !turn.cancel.load(Ordering::Relaxed) => host.waits_refused(e, refused),
                    _ => None,
                };
                match reply {
                    Err(e) if again.is_some() => {
                        let wait = again.unwrap_or_default();
                        refused += 1;
                        events.notice(&format!("{e} Waiting {} s, then sending it again (try {refused}).", wait.as_secs()));
                        if !wait_unless(turn.cancel, wait) {
                            break Err("cancelled".into());
                        }
                    }
                    Err(e) if offline(&e) && !turn.cancel.load(Ordering::Relaxed) && lost.get_or_insert_with(Instant::now).elapsed() < patience => {
                        // Said once: it may take minutes, and a line for each try would bury the conversation.
                        if tries == 0 {
                            events.notice(&format!("No network ({e}). Trying again until it is back."));
                        }
                        let wait = RETRY_WAITS.get(tries).copied().unwrap_or(OFFLINE_WAIT).min(OFFLINE_WAIT);
                        tries += 1;
                        if !wait_unless(turn.cancel, Duration::from_secs(wait)) {
                            break Err("cancelled".into());
                        }
                    }
                    Err(e) if tries < RETRY_WAITS.len() && transient(&e) && !turn.cancel.load(Ordering::Relaxed) => {
                        let wait = RETRY_WAITS[tries];
                        tries += 1;
                        events.notice(&format!("{e} — sending it again in {wait}s ({tries} of {})", RETRY_WAITS.len()));
                        if !wait_unless(turn.cancel, Duration::from_secs(wait)) {
                            break Err(e);
                        }
                    }
                    other => break other,
                }
            };
            let args: usize = reply.as_ref().map(|r| r.message.tool_calls.iter().map(|c| c.arguments.chars().count()).sum()).unwrap_or(0);
            (reply, prompt_bytes, first.map(|f| f - sent), first.map(|f| f.elapsed()).unwrap_or_default(), chars + args)
        };
        let (reply, prompt_bytes, first, streaming, chars) = reply;
        events.end_reply();
        let mut reply = match reply {
            Ok(reply) => reply,
            Err(e) => {
                // Its timing still counts for the turn's speed.
                host.request_done(&RequestDone { usage: None, prompt_bytes, first, streaming, chars });
                return Err(e);
            }
        };
        if let Some(usage) = &reply.usage {
            events.usage(usage);
        }
        host.request_done(&RequestDone { usage: reply.usage.as_ref(), prompt_bytes, first, streaming, chars });
        timing(&format!(
            "llm model={} first_ms={} stream_ms={} chars={} prompt_bytes={}",
            turn.model,
            first.map(|d| d.as_millis()).unwrap_or(0),
            streaming.as_millis(),
            chars,
            prompt_bytes
        ));
        // A call written as text, because the server's tool parser missed it, is run as the call it is.
        if reply.message.tool_calls.is_empty() && !last_step && reply.finish != "cancelled" {
            let tools = host.tools();
            if let Some((calls, rest)) = calls_in_text(&reply.message.content, |name| find_tool(tools, name).is_some()) {
                reply.message.tool_calls = calls;
                reply.message.content = rest;
            }
        }
        if reply.finish == "cancelled" {
            let calls = reply.message.tool_calls.clone();
            host.push(reply.message);
            answer_unrun(host, &calls, "Cancelled by the user.");
            return Err("cancelled".into());
        }
        // Cut off at the model's output limit: a call in it may have half its arguments, so none of them runs.
        // The model is told and goes on, in smaller pieces, bounded like any other continuation.
        if reply.finish == "length" {
            let calls = reply.message.tool_calls.clone();
            let visible = !reply.message.content.trim().is_empty();
            // The output budget was spent while thinking and nothing visible came out: do not keep the empty
            // shell or its truncated thinking. Ask for a visible result, then try once with reasoning off.
            if calls.is_empty() && !visible && !reply.message.reasoning.trim().is_empty() {
                if !last_step && length_think_retries < 1 {
                    length_think_retries += 1;
                    events.discard_reply();
                    events.notice("↻ The reply hit the output limit while thinking; asking for a visible answer.");
                    host.push(Message::harness_note(crate::anomaly::HINT_THINK_ONLY_LENGTH));
                    guard = crate::anomaly::Guard::new();
                    continue;
                }
                if !last_step && length_think_off_used < 1 {
                    length_think_off_used += 1;
                    thinking_off_next = true;
                    events.discard_reply();
                    events.notice("↻ No visible answer yet; retrying once with reasoning off.");
                    host.push(Message::harness_note(crate::anomaly::HINT_THINKING_OFF));
                    guard = crate::anomaly::Guard::new();
                    continue;
                }
                reply.message.content = crate::anomaly::NO_CONTENT.into();
                host.push(reply.message);
                events.notice("The reply was cut off at the model's output limit without a visible answer.");
                return Ok(());
            }
            reply.message.content = crate::anomaly::sanitize_text(&reply.message.content);
            host.push(reply.message);
            answer_unrun(host, &calls, CUT_CALLS);
            if last_step || continuations >= turn.max_continuations {
                events.notice("The reply was cut off at the model's output limit.");
                return Ok(());
            }
            continuations += 1;
            events.notice("↻ The reply was cut off at the model's output limit; asking it to go on.");
            if calls.is_empty() {
                host.push(Message::harness_note(CUT_TEXT));
            }
            guard = crate::anomaly::Guard::new();
            length_think_retries = 0;
            length_think_off_used = 0;
            continue;
        }
        // A degenerate reply (no visible answer, repeated lines, corrupted text, a tool call written as text) is
        // not pushed to the conversation: it is asked for again with a short hint, within a small budget.
        let known_names: Vec<String> = host.tools().iter().map(|t| t.name().to_string()).collect();
        let known = |name: &str| {
            let wanted = crate::calls::meant_tool(name);
            known_names.iter().any(|k| k.eq_ignore_ascii_case(name) || crate::calls::meant_tool(k) == wanted)
        };
        match crate::anomaly::check_known(&mut reply.message, &reply.finish, &mut guard, &known) {
            crate::anomaly::Check::Retry { hint, tag } if !last_step => {
                events.discard_reply();
                events.notice(&format!("↻ {}", crate::anomaly::notice_for(tag)));
                host.push(Message::harness_note(hint));
                continue;
            }
            _ => {}
        }
        let calls = reply.message.tool_calls.clone();
        let empty = calls.is_empty() && reply.message.content.trim().is_empty();
        // An empty reply (no text, no calls) is no answer: asked once to give one, then taken as the end.
        if empty && !nudged && !last_step {
            nudged = true;
            events.discard_reply();
            events.notice("↻ The model sent an empty reply; asking it again.");
            host.push(Message::harness_note(EMPTY_REPLY));
            continue;
        }
        if empty {
            // Some chat templates reject an assistant message with neither text nor calls.
            reply.message.content = crate::anomaly::NO_CONTENT.into();
        }
        host.push(reply.message);
        guard = crate::anomaly::Guard::new();
        length_think_retries = 0;
        length_think_off_used = 0;
        if last_step && !calls.is_empty() {
            answer_unrun(host, &calls, "Not run: the step budget for this message is used up.");
            events.notice(&format!("Stopped after {steps} steps. Say \"continue\" to go on."));
            return Ok(());
        }
        if calls.is_empty() {
            match host.turn_end() {
                Some(message) if continuations < turn.max_continuations && !last_step => {
                    continuations += 1;
                    events.notice(&format!("↻ {}", crate::util::clip(message.lines().next().unwrap_or_default(), 120)));
                    host.push(Message::user(message));
                    continue;
                }
                _ => {
                    // A steer that came in as the answer ended still gets an answer in this turn.
                    if !last_step && take_steer(host, events) {
                        continue;
                    }
                    return Ok(());
                }
            }
        }
        if run_tools(host, events, &calls, turn.cancel, &mut repeats) {
            events.notice("Stopped: the same call was repeated without progress.");
            return Ok(());
        }
        if let Some(notice) = host.after_tools() {
            events.notice(&notice);
            return Ok(());
        }
        take_steer(host, events);
    }
}

/// Decides each call in order (asking the user where needed), then runs them: reads in parallel, the rest one by
/// one. Every call gets its answer in the conversation.
fn run_tools(host: &mut dyn Harness, events: &mut dyn Events, calls: &[ToolCall], cancel: &AtomicBool, repeats: &mut RepeatTracker) -> bool {
    struct Job {
        index: usize,
        tool: Arc<dyn Tool>,
        args: Value,
    }
    let mut outputs: Vec<Option<ToolOutput>> = vec![None; calls.len()];
    let mut blocked: Vec<bool> = vec![false; calls.len()];
    let mut reflections: Vec<String> = Vec::new();
    let mut jobs: Vec<Job> = Vec::new();
    for (index, call) in calls.iter().enumerate() {
        if let Some(output) = host.intercept(call) {
            outputs[index] = Some(output);
            continue;
        }
        let Some(tool) = find_tool(host.tools(), &call.name) else {
            let names: Vec<&str> = host.tools().iter().map(|t| t.name()).collect();
            outputs[index] = Some(ToolOutput::err(format!("There is no tool called {}. The tools are: {}.", call.name, names.join(", "))));
            continue;
        };
        let mut args: Value = match parse_arguments(&call.arguments) {
            Ok(v) => v,
            Err(e) => {
                outputs[index] = Some(ToolOutput::err(format!(
                    "The arguments are not valid JSON ({e}). Send them again as one JSON object, with quotes and newlines inside strings escaped."
                )));
                continue;
            }
        };
        // An identical call whose output has not changed three times in a row is not worth running again: the
        // model is told so instead, and has to use the output it has or change its approach.
        let key = call_key(call);
        let guard_off = repeat_guard_off_env();
        let observe = repeat_observe();
        if !guard_off && !repeat_exempt(call) {
            if repeats.fuse {
                outputs[index] = Some(ToolOutput::err("Not run: the turn stopped after repeated identical calls."));
                blocked[index] = true;
                continue;
            }
            let exact = exact_call_key(call);
            let blocked_count = repeats.keys.get(&key).and_then(|state| state.exact.get(&exact)).filter(|(n, _)| *n >= REPEAT_BLOCK_AT).map(|(n, _)| *n);
            if let Some(count) = blocked_count {
                if observe {
                    // Simulate the block bookkeeping without blocking or injecting: the call still runs, but its
                    // output is not counted as a new run, and reflection/fuse would-be events are logged.
                    eprintln!("[repeat-guard][observe] tag=block tool={} count={} args={}", call.name, count, crate::util::clip(&call.arguments, 120));
                    let blocked_times = {
                        let state = repeats.keys.get_mut(&key).expect("just checked");
                        state.blocked += 1;
                        state.blocked
                    };
                    if blocked_times >= 2 && !repeats.keys.get(&key).is_some_and(|s| s.reflected) && repeats.reflects < REPEAT_MAX_REFLECTS {
                        if let Some(s) = repeats.keys.get_mut(&key) {
                            s.reflected = true;
                        }
                        repeats.reflects += 1;
                        eprintln!("[repeat-guard][observe] tag=reflection tool={} blocked_times={blocked_times}", call.name);
                    }
                    if blocked_times >= REPEAT_BLOCK_MAX {
                        eprintln!("[repeat-guard][observe] tag=fuse tool={} blocked_times={blocked_times}", call.name);
                    }
                    blocked[index] = true;
                } else {
                    let blocked_times = {
                        let state = repeats.keys.get_mut(&key).expect("just checked");
                        state.blocked += 1;
                        state.blocked
                    };
                    let fuse = blocked_times >= REPEAT_BLOCK_MAX;
                    let mut reason = serde_json::json!({
                        "error": "DUPLICATE_CALL_BLOCKED",
                        "tool": call.name,
                        "args": crate::util::clip(&call.arguments, 300),
                        "count": count,
                        "blocked_times": blocked_times,
                        "instruction": format!(
                            "Not run: you have already made this exact call {} times and it gave the same output each time. Use what it gave you, try something different, or tell the user what is in the way.",
                            count
                        ),
                    });
                    if fuse {
                        reason["terminate"] = serde_json::json!(true);
                        repeats.fuse = true;
                    }
                    let mut blocked_out = ToolOutput::err(reason.to_string());
                    blocked_out.structured = true;
                    outputs[index] = Some(blocked_out);
                    blocked[index] = true;
                    let first_reflection = blocked_times >= 2 && !repeats.keys.get(&key).is_some_and(|s| s.reflected) && repeats.reflects < REPEAT_MAX_REFLECTS;
                    if first_reflection {
                        if let Some(s) = repeats.keys.get_mut(&key) {
                            s.reflected = true;
                        }
                        repeats.reflects += 1;
                        reflections.push(
                            "A call was blocked again because it keeps giving the same output. Do not send it again: read what \
                             you already have, change the approach, or tell the user what is blocking you."
                                .to_string(),
                        );
                    }
                    continue;
                }
            }
        }
        jobs.push(Job { index, tool, args });
        if cancel.load(Ordering::Relaxed) {
            break;
        }
    }

    // Judge each call right before it runs, against the working directory it will actually use: a `cd` in an
    // earlier call of the same message must not let a later file write slip outside the project unchecked.
    let mut pending: Vec<Option<Job>> = jobs.into_iter().map(Some).collect();
    let mut i = 0;
    while i < pending.len() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Some(first) = pending[i].as_ref() else {
            i += 1;
            continue;
        };
        let kind = first.tool.kind(&first.args);
        let mut end = i + 1;
        // A run of read-only calls goes in parallel; anything else runs alone.
        if kind == Kind::Read {
            while end < pending.len() {
                match pending[end].as_ref() {
                    Some(job) if job.tool.kind(&job.args) == Kind::Read => end += 1,
                    _ => break,
                }
            }
        }
        let cwd = host.cwd().to_path_buf();
        let mut batch: Vec<Job> = Vec::new();
        for slot in pending[i..end].iter_mut() {
            let Some(job) = slot.take() else { continue };
            let Job { index, tool, mut args } = job;
            let allowed = match host.pre_tool(tool.as_ref(), &mut args) {
                Decision::Allow => true,
                Decision::Deny(reason) => {
                    events.tool_start(tool.name(), &tool.summary(&args));
                    let output = ToolOutput::err(format!("Not allowed: {reason}"));
                    events.tool_end(tool.name(), &output);
                    outputs[index] = Some(output);
                    false
                }
                Decision::Ask(reason) => {
                    let yes = host.ask(tool.as_ref(), &args, &reason, events);
                    if !yes {
                        outputs[index] = Some(ToolOutput::err("The user declined this tool call. Ask them how to go on, or try another way."));
                    }
                    yes
                }
            };
            if allowed {
                batch.push(Job { index, tool, args });
            }
        }
        if batch.is_empty() {
            i = end;
            continue;
        }
        for job in &batch {
            events.tool_start(job.tool.name(), &job.tool.summary(&job.args));
            host.tool_started(job.tool.as_ref(), &job.args);
        }
        let ctx = ToolCtx { cwd: &cwd, root: &cwd, cancel, interactive: host.interactive() };
        let tool_started = Instant::now();
        let results: Vec<ToolOutput> = if batch.len() == 1 {
            vec![host.run_one(batch[0].tool.as_ref(), &batch[0].args, &ctx, events)]
        } else {
            std::thread::scope(|scope| {
                let handles: Vec<_> = batch.iter().map(|job| scope.spawn(|| job.tool.run(&job.args, &ctx))).collect();
                handles.into_iter().map(|h| h.join().unwrap_or_else(|_| ToolOutput::err("The tool crashed."))).collect()
            })
        };
        let tool_ms = tool_started.elapsed().as_millis();
        for (job, mut output) in batch.iter().zip(results) {
            timing(&format!("tool {} ms={} ok={}", job.tool.name(), tool_ms, !output.is_error));
            host.post_tool(job.tool.as_ref(), &job.args, &mut output);
            events.tool_end(job.tool.name(), &output);
            if let Some(cwd) = output.cwd.clone() {
                host.set_cwd(cwd);
            }
            outputs[job.index] = Some(output);
        }
        i = end;
        if host.stop_tools() {
            break;
        }
    }

    let mut progress = false;
    for (index, (call, output)) in calls.iter().zip(outputs).enumerate() {
        let images = output.as_ref().map(|o| o.images.clone()).unwrap_or_default();
        let failed = output.as_ref().is_some_and(|o| o.is_error);
        let timed_out = output.as_ref().is_some_and(|o| o.timed_out);
        if !failed && matches!(crate::calls::meant_tool(&call.name).as_str(), "edit" | "write") {
            progress = true;
        }
        let mut content = match output {
            Some(o) if o.is_error && !o.structured && !o.content.starts_with("Error") => format!("Error: {}", o.content),
            Some(o) => o.content,
            None => "Cancelled by the user.".into(),
        };
        // A blocked call is not a new output: its state stays as it was, so the next identical call is blocked too.
        // Exempt git inspection commands are not counted at all.
        let guard_off = repeat_guard_off_env();
        let observe = repeat_observe();
        if !blocked[index] && !repeat_exempt(call) && !guard_off {
            let hash = output_hash(&content);
            let RepeatTracker { keys, injects, escalations, .. } = repeats;
            let state = keys.entry(call_key(call)).or_default();
            if state.last_hash == Some(hash) {
                state.count += 1;
            } else {
                state.count = 1;
                state.last_hash = Some(hash);
                state.streak_reminded = false;
            }
            let exact = exact_call_key(call);
            let entry = state.exact.entry(exact).or_insert((0, None));
            if entry.1 == Some(hash) {
                entry.0 += 1;
            } else {
                *entry = (1, Some(hash));
            }
            state.total += 1;
            state.recent.push(hash);
            if state.recent.len() > 3 {
                state.recent.remove(0);
            }
            let tail_uniform = state.recent.len() >= 3 && state.recent.iter().all(|h| *h == state.recent[2]);
            let tier = REPEAT_ESCALATE_AT.iter().filter(|t| state.total >= **t).count() as u32;
            let mut reminder: Option<String> = None;
            let mut tag = "reminder";
            if tail_uniform && tier > state.escalated && *escalations < REPEAT_MAX_ESCALATIONS {
                state.escalated = tier;
                *escalations += 1;
                tag = "escalation";
                reminder = Some(repeat_escalation_note(state.total));
            } else if tail_uniform && state.total >= REPEAT_RULE_B_AT && !state.rule_b_fired && *injects < REPEAT_MAX_INJECTS {
                state.rule_b_fired = true;
                *injects += 1;
                tag = "rule-b";
                reminder = Some(repeat_rule_b_note(state.total));
            } else if state.count >= REPEAT_NOTE_AT && !state.streak_reminded && *injects < REPEAT_MAX_INJECTS {
                state.streak_reminded = true;
                *injects += 1;
                tag = "streak";
                reminder = Some(repeat_note(state.count));
            }
            if let Some(text) = reminder {
                if observe {
                    eprintln!("[repeat-guard][observe] tag={tag} tool={} total={} count={}", call.name, state.total, state.count);
                } else {
                    content.push_str(&text);
                }
            }
        }
        // A command that runs into its timeout twice is a stuck approach, not a slow one. Uses the tool's own
        // timeout signal (not a substring of output) and applies to exempt commands too.
        if timed_out && !guard_off {
            repeats.timeouts += 1;
            if repeats.timeouts >= TIMEOUT_REPEAT_AT && !repeats.timeout_reminded && repeats.injects < REPEAT_MAX_INJECTS {
                repeats.timeout_reminded = true;
                repeats.injects += 1;
                if observe {
                    eprintln!("[repeat-guard][observe] tag=timeout count={}", repeats.timeouts);
                } else {
                    content.push_str(
                        "\n\n[A command has timed out twice this turn. The command or the approach is probably wrong: do not \
                         run it again unchanged — change the command, narrow the scope, or tell the user what is blocking it.]",
                    );
                }
            }
        }
        let mut message = Message::tool(&call.id, content);
        message.images = images;
        host.push(message);
    }
    // A successful change to the workspace is progress: the same call may now give a different answer.
    if progress {
        repeats.keys.clear();
    }
    for text in reflections {
        host.push(Message::note(text));
    }
    repeats.fuse
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::Reply;
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::Mutex;

    /// Answers each request with the next reply, and keeps what it was sent.
    struct Script {
        replies: Mutex<Vec<(Message, &'static str)>>,
        seen: Mutex<Vec<Vec<Message>>>,
        efforts: Mutex<Vec<Option<String>>>,
    }

    impl Provider for Script {
        fn name(&self) -> &str {
            "script"
        }
        fn stream(&self, request: &Request, on: &mut dyn FnMut(Delta), _cancel: &AtomicBool) -> Result<Reply, String> {
            self.seen.lock().unwrap().push(request.messages.to_vec());
            self.efforts.lock().unwrap().push(request.effort.map(String::from));
            let mut replies = self.replies.lock().unwrap();
            let (message, finish) = if replies.is_empty() { (Message::assistant_text("done"), "stop") } else { replies.remove(0) };
            on(Delta::Text(&message.content));
            Ok(Reply { message, usage: None, finish: finish.into() })
        }
        fn models(&self) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }
    }

    struct Echo;
    impl Tool for Echo {
        fn name(&self) -> &str {
            "echo"
        }
        fn description(&self) -> &str {
            "echo"
        }
        fn parameters(&self) -> Value {
            json!({"type": "object"})
        }
        fn kind(&self, _args: &Value) -> Kind {
            Kind::Read
        }
        fn run(&self, args: &Value, _ctx: &ToolCtx) -> ToolOutput {
            ToolOutput::ok(format!("echo {}", args["text"].as_str().unwrap_or_default()))
        }
    }

    struct Host {
        messages: Vec<Message>,
        tools: Vec<Arc<dyn Tool>>,
        cwd: PathBuf,
    }

    impl Harness for Host {
        fn waits_offline(&self) -> Duration {
            Duration::from_secs(60)
        }
        fn waits_refused(&self, error: &str, tries: usize) -> Option<Duration> {
            (error.starts_with("Rate limit") && tries < 2).then_some(Duration::from_millis(20))
        }
        fn messages(&self) -> &[Message] {
            &self.messages
        }
        fn push(&mut self, message: Message) {
            self.messages.push(message);
        }
        fn tools(&self) -> &[Arc<dyn Tool>] {
            &self.tools
        }
        fn cwd(&self) -> &Path {
            &self.cwd
        }
    }

    #[derive(Default)]
    struct Screen(Vec<String>);
    impl Events for Screen {
        fn text(&mut self, _text: &str) {}
        fn thinking(&mut self, _text: &str) {}
        fn end_reply(&mut self) {}
        fn tool_start(&mut self, name: &str, _summary: &str) {
            self.0.push(format!("start {name}"));
        }
        fn tool_end(&mut self, _name: &str, _output: &ToolOutput) {}
        fn approve(&mut self, _name: &str, _summary: &str, _reason: &str) -> Approval {
            Approval::No
        }
        fn notice(&mut self, text: &str) {
            self.0.push(text.to_string());
        }
    }

    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    fn call(name: &str, arguments: &str) -> Message {
        let mut m = Message::assistant_text("");
        m.tool_calls = vec![ToolCall { id: format!("c{}", NEXT.fetch_add(1, Ordering::Relaxed)), name: name.into(), arguments: arguments.into() }];
        m
    }

    fn turn(replies: Vec<(Message, &'static str)>, budget: usize) -> (Host, Screen, Vec<Vec<Message>>) {
        let provider = Script { replies: Mutex::new(replies), seen: Mutex::new(Vec::new()), efforts: Mutex::new(Vec::new()) };
        let mut host = Host { messages: vec![Message::user("hi")], tools: vec![Arc::new(Echo)], cwd: std::env::temp_dir() };
        let mut screen = Screen::default();
        let cancel = AtomicBool::new(false);
        let settings =
            Turn { provider: &provider, model: "m", system: "", effort: None, schemas: &[], budget, max_continuations: MAX_CONTINUATIONS, cancel: &cancel };
        run(&settings, &mut host, &mut screen).unwrap();
        let seen = provider.seen.into_inner().unwrap();
        (host, screen, seen)
    }

    #[test]
    fn no_network_is_told_from_a_server_that_failed() {
        for e in [
            "io: failed to lookup address information: nodename nor servname provided, or not known",
            "io: failed to lookup address information: Temporary failure in name resolution",
            "io: Network is unreachable (os error 51)",
            "error sending request: dns error: No route to host",
        ] {
            assert!(offline(e) && transient(e), "{e}");
        }
        for e in ["io: Connection refused (os error 61)", "HTTP 503: busy", "HTTP 401: bad key", "timed out"] {
            assert!(!offline(e), "{e}");
        }
    }

    /// Has no network for the first tries, then answers.
    struct Away(std::sync::atomic::AtomicUsize);
    impl Provider for Away {
        fn name(&self) -> &str {
            "away"
        }
        fn stream(&self, _: &Request, _: &mut dyn FnMut(Delta), _: &AtomicBool) -> Result<Reply, String> {
            if self.0.fetch_add(1, Ordering::Relaxed) == 0 {
                return Err("io: failed to lookup address information".into());
            }
            Ok(Reply { message: Message::assistant_text("Back."), usage: None, finish: "stop".into() })
        }
        fn models(&self) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }
    }

    /// Says "not now" this many times, then answers.
    struct Busy(std::sync::atomic::AtomicUsize, usize);
    impl Provider for Busy {
        fn name(&self) -> &str {
            "busy"
        }
        fn stream(&self, _: &Request, _: &mut dyn FnMut(Delta), _: &AtomicBool) -> Result<Reply, String> {
            if self.0.fetch_add(1, Ordering::Relaxed) < self.1 {
                return Err("Rate limit reached for m.".into());
            }
            Ok(Reply { message: Message::assistant_text("Here."), usage: None, finish: "stop".into() })
        }
        fn models(&self) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }
    }

    #[test]
    fn a_refused_request_is_sent_again_as_often_as_the_host_says() {
        for (refusals, sent, ends) in [(2, 3, Ok(())), (9, 3, Err("Rate limit reached for m.".to_string()))] {
            let cancel = AtomicBool::new(false);
            let provider = Busy(Default::default(), refusals);
            let turn = Turn { provider: &provider, model: "m", system: "", effort: None, schemas: &[], budget: 3, max_continuations: 1, cancel: &cancel };
            let mut host = Host { messages: vec![Message::user("hi")], tools: Vec::new(), cwd: PathBuf::from(".") };
            let mut screen = Screen::default();
            assert_eq!(run(&turn, &mut host, &mut screen), ends);
            assert_eq!(provider.0.load(Ordering::Relaxed), sent);
            assert_eq!(screen.0.iter().filter(|n| n.contains("sending it again")).count(), 2, "{:?}", screen.0);
        }
    }

    #[test]
    fn a_request_waits_for_the_network_to_come_back() {
        let cancel = AtomicBool::new(false);
        let provider = Away(Default::default());
        let turn = Turn { provider: &provider, model: "m", system: "", effort: None, schemas: &[], budget: 3, max_continuations: 1, cancel: &cancel };
        let mut host = Host { messages: vec![Message::user("hi")], tools: Vec::new(), cwd: PathBuf::from(".") };
        let mut screen = Screen::default();
        run(&turn, &mut host, &mut screen).unwrap();
        assert_eq!(host.messages.last().unwrap().content, "Back.");
        assert_eq!(screen.0.iter().filter(|n| n.contains("No network")).count(), 1, "{:?}", screen.0);
    }

    #[test]
    fn a_tool_call_runs_and_its_result_goes_back() {
        let (host, _, seen) = turn(vec![(call("Echo", r#"{"text": "x"}"#), "tool_calls")], MAX_STEPS);
        assert_eq!(seen.len(), 2);
        assert_eq!(host.messages[2].content, "echo x");
        assert_eq!(host.messages.last().unwrap().content, "done");
    }

    #[test]
    fn a_call_written_as_text_runs() {
        let text = Message::assistant_text("Let me look.\n<tool_call>{\"name\": \"echo\", \"arguments\": {\"text\": \"y\"}}</tool_call>");
        let (host, _, _) = turn(vec![(text, "stop")], MAX_STEPS);
        assert_eq!(host.messages[1].content, "Let me look.");
        assert_eq!(host.messages[2].content, "echo y");
    }

    #[test]
    fn a_reply_cut_off_goes_on_and_its_call_never_runs() {
        let (host, screen, _) = turn(vec![(call("echo", r#"{"text": "#), "length"), (Message::assistant_text("half"), "length")], MAX_STEPS);
        assert_eq!(host.messages[2].content, CUT_CALLS, "the cut call is answered, not run");
        assert!(!screen.0.iter().any(|l| l.starts_with("start")));
        assert_eq!(host.messages[4].content, CUT_TEXT);
        assert_eq!(host.messages.last().unwrap().content, "done");
    }

    #[test]
    fn an_empty_reply_is_asked_again_once() {
        let (host, _, seen) = turn(vec![(Message::assistant_text(""), "stop"), (Message::assistant_text(" "), "stop")], MAX_STEPS);
        assert_eq!(seen.len(), 2, "nudged once, then taken as the end");
        assert_eq!(host.messages[1].content, EMPTY_REPLY, "the empty shell is not kept");
        assert_eq!(host.messages.last().unwrap().content, crate::anomaly::NO_CONTENT);
    }

    #[test]
    fn the_last_step_has_no_tools_and_says_so() {
        let replies = (0..5).map(|_| (call("echo", r#"{"text": "again"}"#), "tool_calls")).collect();
        let (host, screen, seen) = turn(replies, 3);
        assert_eq!(seen.len(), 4, "the budget, then one request without tools");
        assert!(host.messages.iter().any(|m| m.note && m.content == LAST_STEP));
        assert!(host.messages.iter().any(|m| m.content.contains("made this exact call 3 times")));
        assert!(screen.0.last().unwrap().starts_with("Stopped after 4 steps"));
        assert_eq!(host.messages.last().unwrap().content, "Not run: the step budget for this message is used up.");
    }

    #[test]
    fn a_degenerate_reply_is_not_kept_and_asked_again() {
        let spam = "the same line\n".repeat(20);
        let (host, screen, seen) = turn(vec![(Message::assistant_text(&spam), "stop"), (Message::assistant_text("fixed"), "stop")], MAX_STEPS);
        assert_eq!(seen.len(), 2, "the degenerate reply was asked for again");
        assert!(!host.messages.iter().any(|m| m.content.contains("the same line")), "it never entered the conversation");
        assert!(host.messages.iter().any(|m| m.content == crate::anomaly::HINT_REPETITION), "the retry carried a hint");
        assert_eq!(host.messages.last().unwrap().content, "fixed");
        assert!(screen.0.iter().any(|l| l.contains("repeated itself")), "{:?}", screen.0);
    }

    #[test]
    fn a_literal_hermes_tool_call_is_rebuilt_and_run() {
        let text = Message::assistant_text("Let me look.\n<tool_call>Echo\n<arg_key>text</arg_key>\n<arg_value>y</arg_value>\n</tool_call>");
        let (host, _, _) = turn(vec![(text, "stop")], MAX_STEPS);
        assert_eq!(host.messages[1].content, "Let me look.");
        assert_eq!(host.messages[1].tool_calls.len(), 1);
        assert_eq!(host.messages[1].tool_calls[0].name, "Echo");
        assert_eq!(host.messages[2].content, "echo y");
    }

    #[test]
    fn a_thinking_only_cut_off_reply_retries_with_reasoning_off() {
        let thinking_only = |n: usize| Message { role: "assistant".into(), reasoning: format!("thinking {n}"), ..Default::default() };
        let provider = Script {
            replies: Mutex::new(vec![(thinking_only(1), "length"), (thinking_only(2), "length"), (Message::assistant_text("answer"), "stop")]),
            seen: Mutex::new(Vec::new()),
            efforts: Mutex::new(Vec::new()),
        };
        let mut host = Host { messages: vec![Message::user("hi")], tools: vec![Arc::new(Echo)], cwd: std::env::temp_dir() };
        let cancel = AtomicBool::new(false);
        let settings =
            Turn { provider: &provider, model: "m", system: "", effort: None, schemas: &[], budget: 10, max_continuations: MAX_CONTINUATIONS, cancel: &cancel };
        let mut screen = Screen::default();
        run(&settings, &mut host, &mut screen).unwrap();
        let seen = provider.seen.into_inner().unwrap();
        let efforts = provider.efforts.into_inner().unwrap();
        assert_eq!(seen.len(), 3, "two guided retries, then the answer");
        assert_eq!(efforts[2].as_deref(), Some("off"), "the last retry turns reasoning off");
        assert!(host.messages.iter().any(|m| m.content == crate::anomaly::HINT_THINK_ONLY_LENGTH));
        assert_eq!(host.messages.last().unwrap().content, "answer");
    }

    #[test]
    fn an_identical_call_with_unchanged_output_is_eventually_blocked() {
        let replies = (0..5).map(|_| (call("echo", r#"{"text": "same"}"#), "tool_calls")).collect();
        let (host, screen, _) = turn(replies, 10);
        let results: Vec<&str> = host.messages.iter().filter(|m| m.role == "tool").map(|m| m.content.as_str()).collect();
        assert_eq!(results.len(), 5, "every call still gets an answer");
        assert_eq!(results.iter().filter(|r| r.contains("echo same")).count(), 3, "only the first three ran");
        assert!(results[3].contains("Not run: you have already made this exact call 3 times"), "{}", results[3]);
        assert!(results[2].contains("made this exact call 3 times"), "the third run is noted");
        assert!(screen.0.iter().any(|l| l.starts_with("start echo")), "the tool ran at least once");
    }

    #[test]
    fn repeat_guard_switches_are_parsed() {
        assert!(repeat_guard_off(Some("off")) && repeat_guard_off(Some("0")) && !repeat_guard_off(Some("on")) && !repeat_guard_off(None));
        assert!(repeat_observe_on(Some("1")) && repeat_observe_on(Some("yes")) && !repeat_observe_on(Some("off")));
    }

    #[test]
    fn parameterised_commands_share_a_template_but_quoted_arguments_do_not() {
        assert_eq!(templateize_command("head -n 50 file1"), templateize_command("head -n 60 file2"));
        assert_eq!(templateize_command("/tmp/build116.go"), "/tmp/build#.go");
        assert_eq!(templateize_command("sleep 5"), "sleep #");
        assert_eq!(templateize_command("./migrate.sh 4"), "./migrate.sh 4");
        assert_eq!(templateize_command("sed -n '10,20p' x"), "sed -n '10,20p' x");
        assert_ne!(templateize_command("sed -n '10p' x"), templateize_command("sed -n '20p' x"));
        assert_eq!(templateize_command("echo 2>&1"), "echo 2>&1");
        // Flags that take no value do not fold the following number, and sed expressions stay distinct.
        assert_ne!(templateize_command("cat -n 1"), templateize_command("cat -n 2"));
        assert_ne!(templateize_command("grep -i 1"), templateize_command("grep -i 2"));
        assert_ne!(templateize_command("sed s/1/2/ x"), templateize_command("sed s/3/4/ x"));
        // Quoted arguments keep their spaces and digits.
        assert_ne!(templateize_command("grep \"foo 1\" f"), templateize_command("grep \"foo 2\" f"));
        assert_ne!(templateize_command("echo \"a  b\""), templateize_command("echo \"a b\""));
        let a = ToolCall { id: "a".into(), name: "bash".into(), arguments: r#"{"command":"head -n 50 file1"}"#.into() };
        let b = ToolCall { id: "b".into(), name: "bash".into(), arguments: r#"{"command":"head   -n  60  file2"}"#.into() };
        assert_eq!(call_key(&a), call_key(&b));
        let r1 = ToolCall { id: "r1".into(), name: "read".into(), arguments: r#"{"path":"a.rs","limit":10}"#.into() };
        let r2 = ToolCall { id: "r2".into(), name: "read".into(), arguments: r#"{"file_path":"a.rs","limit":10}"#.into() };
        let r3 = ToolCall { id: "r3".into(), name: "read".into(), arguments: r#"{"path":"b.rs","limit":10}"#.into() };
        assert_eq!(call_key(&r1), call_key(&r2), "read aliases and argument order are one call");
        assert_ne!(call_key(&r1), call_key(&r3));
    }

    #[test]
    fn a_different_command_sharing_the_template_is_not_blocked() {
        let calls: Vec<_> = ["head -n 50 file1", "head -n 50 file1", "head -n 50 file1", "head -n 60 file1", "head -n 60 file1"]
            .iter()
            .map(|cmd| {
                let mut m = Message::assistant_text("");
                m.tool_calls =
                    vec![ToolCall { id: format!("h{}", cmd.len()), name: "bash".into(), arguments: serde_json::json!({"command": cmd}).to_string() }];
                m
            })
            .collect();
        let replies: Vec<(Message, &str)> = calls.into_iter().map(|m| (m, "tool_calls")).collect();
        struct Fixed;
        impl Tool for Fixed {
            fn name(&self) -> &str {
                "bash"
            }
            fn description(&self) -> &str {
                "bash"
            }
            fn parameters(&self) -> Value {
                json!({"type": "object"})
            }
            fn kind(&self, _: &Value) -> Kind {
                Kind::Exec
            }
            fn run(&self, _: &Value, _: &ToolCtx) -> ToolOutput {
                ToolOutput::ok("same output")
            }
        }
        let provider = Script {
            replies: Mutex::new(replies.into_iter().chain(std::iter::once((Message::assistant_text("done"), "stop"))).collect()),
            seen: Mutex::new(Vec::new()),
            efforts: Mutex::new(Vec::new()),
        };
        let mut host = Host { messages: vec![Message::user("hi")], tools: vec![Arc::new(Fixed)], cwd: std::env::temp_dir() };
        let cancel = AtomicBool::new(false);
        let settings =
            Turn { provider: &provider, model: "m", system: "", effort: None, schemas: &[], budget: 20, max_continuations: MAX_CONTINUATIONS, cancel: &cancel };
        run(&settings, &mut host, &mut Screen::default()).unwrap();
        let results: Vec<&str> = host.messages.iter().filter(|m| m.role == "tool").map(|m| m.content.as_str()).collect();
        assert_eq!(results.len(), 5);
        assert!(!results.iter().any(|r| r.contains("DUPLICATE_CALL_BLOCKED")), "new exact command is not blocked: {results:?}");
    }

    #[test]
    fn a_blocked_call_gets_a_structured_reason_and_the_turn_fuses_after_repeated_blocks() {
        let replies = (0..11).map(|_| (call("echo", r#"{"text": "same"}"#), "tool_calls")).collect();
        let (host, screen, _) = turn(replies, 20);
        let blocked: Vec<&str> =
            host.messages.iter().filter(|m| m.role == "tool" && m.content.contains("DUPLICATE_CALL_BLOCKED")).map(|m| m.content.as_str()).collect();
        assert!(blocked.len() >= 2, "blocked calls carry a JSON reason: {:?}", blocked);
        let reason: Value = serde_json::from_str(blocked[0]).expect("block reason is JSON without an Error prefix");
        let _ = &reason;
        assert_eq!(reason["error"], "DUPLICATE_CALL_BLOCKED");
        assert_eq!(reason["tool"], "echo");
        assert!(reason["blocked_times"].as_u64().unwrap() >= 1);
        assert!(blocked.iter().any(|b| b.contains("\"terminate\":true")), "the eighth block fuses the turn");
        assert!(host.messages.iter().any(|m| m.note && m.content.contains("blocked again")), "a reflection follows the second block");
        assert!(screen.0.iter().any(|l| l.contains("repeated without progress")), "{:?}", screen.0);
    }

    fn run_seq(outputs: Vec<String>) -> Vec<String> {
        struct Seq(std::sync::Mutex<std::collections::VecDeque<String>>);
        impl Tool for Seq {
            fn name(&self) -> &str {
                "seq"
            }
            fn description(&self) -> &str {
                "seq"
            }
            fn parameters(&self) -> Value {
                json!({"type": "object"})
            }
            fn kind(&self, _args: &Value) -> Kind {
                Kind::Read
            }
            fn run(&self, _args: &Value, _ctx: &ToolCtx) -> ToolOutput {
                ToolOutput::ok(self.0.lock().unwrap().pop_front().unwrap_or_default())
            }
        }
        let replies = (0..outputs.len()).map(|_| (call("seq", "{}"), "tool_calls")).chain(std::iter::once((Message::assistant_text("done"), "stop"))).collect();
        let provider = Script { replies: Mutex::new(replies), seen: Mutex::new(Vec::new()), efforts: Mutex::new(Vec::new()) };
        let mut host = Host { messages: vec![Message::user("hi")], tools: vec![Arc::new(Seq(Mutex::new(outputs.into())))], cwd: std::env::temp_dir() };
        let cancel = AtomicBool::new(false);
        let settings =
            Turn { provider: &provider, model: "m", system: "", effort: None, schemas: &[], budget: 60, max_continuations: MAX_CONTINUATIONS, cancel: &cancel };
        run(&settings, &mut host, &mut Screen::default()).unwrap();
        host.messages.iter().filter(|m| m.role == "tool").map(|m| m.content.clone()).collect()
    }

    #[test]
    fn repeated_runs_escalate_the_reminder_when_the_output_stops_changing() {
        // Rule-b: calls 1-7 differ, then 8-10 are the same.
        let mut outputs: Vec<String> = (1..=7).map(|i| format!("first {i}")).collect();
        outputs.extend((0..3).map(|_| "same-x".to_string()));
        let results = run_seq(outputs);
        assert!(results.iter().any(|r| r.contains("not making progress")), "rule-b reminder: {results:?}");
        // Escalation: 29 different outputs, then 30-32 the same, so the total reaches 32 with a uniform tail.
        let mut outputs: Vec<String> = (1..=29).map(|i| format!("second {i}")).collect();
        outputs.extend((0..3).map(|_| "same-y".to_string()));
        let results = run_seq(outputs);
        assert!(results.iter().any(|r| r.contains("Stop repeating it")), "escalation reminder: {results:?}");
    }

    #[test]
    fn two_timeouts_in_a_turn_ask_for_a_different_approach() {
        struct Slow;
        impl Tool for Slow {
            fn name(&self) -> &str {
                "bash"
            }
            fn description(&self) -> &str {
                "slow"
            }
            fn parameters(&self) -> Value {
                json!({"type": "object"})
            }
            fn kind(&self, _args: &Value) -> Kind {
                Kind::Exec
            }
            fn run(&self, args: &Value, _ctx: &ToolCtx) -> ToolOutput {
                let mut out = ToolOutput::err(format!("out\n[stopped after {} s]", args["n"].as_u64().unwrap_or(1)));
                out.timed_out = true;
                out
            }
        }
        let provider = Script {
            replies: Mutex::new(vec![
                (call("bash", r#"{"command":"build 1","n":1}"#), "tool_calls"),
                (call("bash", r#"{"command":"build 2","n":2}"#), "tool_calls"),
                (Message::assistant_text("done"), "stop"),
            ]),
            seen: Mutex::new(Vec::new()),
            efforts: Mutex::new(Vec::new()),
        };
        let mut host = Host { messages: vec![Message::user("hi")], tools: vec![Arc::new(Slow)], cwd: std::env::temp_dir() };
        let cancel = AtomicBool::new(false);
        let settings =
            Turn { provider: &provider, model: "m", system: "", effort: None, schemas: &[], budget: 10, max_continuations: MAX_CONTINUATIONS, cancel: &cancel };
        run(&settings, &mut host, &mut Screen::default()).unwrap();
        assert!(host.messages.iter().any(|m| m.role == "tool" && m.content.contains("timed out twice")), "timeout reminder injected");
    }

    #[test]
    fn call_key_keeps_whitespace_inside_string_values() {
        let a = ToolCall { id: "a".into(), name: "bash".into(), arguments: r#"{"command":"echo 'a b'"}"#.into() };
        let b = ToolCall { id: "b".into(), name: "bash".into(), arguments: r#"{"command":"echo 'ab'"}"#.into() };
        assert_ne!(call_key(&a), call_key(&b));
        let c = ToolCall { id: "c".into(), name: "bash".into(), arguments: r#"{ "command" : "echo 'a b'" }"#.into() };
        assert_eq!(call_key(&a), call_key(&c), "formatting differences still share a key");
    }

    #[test]
    fn timing_is_opt_in() {
        assert!(timing_on(Some("1")) && timing_on(Some("true")) && timing_on(Some("on")));
        assert!(!timing_on(None) && !timing_on(Some("0")) && !timing_on(Some("off")));
    }

    #[test]
    fn repeated_git_inspection_is_not_blocked() {
        let call_git = || {
            let mut m = Message::assistant_text("");
            m.tool_calls = vec![ToolCall {
                id: format!("g{}", NEXT.fetch_add(1, Ordering::Relaxed)),
                name: "bash".into(),
                arguments: r#"{"command":"git status"}"#.into(),
            }];
            m
        };
        let replies = (0..5).map(|_| (call_git(), "tool_calls")).collect();
        let (host, _, _) = turn(replies, 10);
        assert!(!host.messages.iter().any(|m| m.content.contains("Not run")), "git status is exempt from repeat blocking");
    }

    #[test]
    fn a_declined_call_is_answered() {
        struct Asks(Host);
        impl Harness for Asks {
            fn messages(&self) -> &[Message] {
                &self.0.messages
            }
            fn push(&mut self, message: Message) {
                self.0.messages.push(message);
            }
            fn tools(&self) -> &[Arc<dyn Tool>] {
                &self.0.tools
            }
            fn cwd(&self) -> &Path {
                &self.0.cwd
            }
            fn pre_tool(&mut self, _tool: &dyn Tool, _args: &mut Value) -> Decision {
                Decision::Ask("it may".into())
            }
        }
        let provider = Script { replies: Mutex::new(vec![(call("echo", "{}"), "tool_calls")]), seen: Mutex::new(Vec::new()), efforts: Mutex::new(Vec::new()) };
        let mut host = Asks(Host { messages: vec![Message::user("hi")], tools: vec![Arc::new(Echo)], cwd: std::env::temp_dir() });
        let cancel = AtomicBool::new(false);
        let settings = Turn { provider: &provider, model: "m", system: "", effort: None, schemas: &[], budget: 10, max_continuations: 2, cancel: &cancel };
        run(&settings, &mut host, &mut Screen::default()).unwrap();
        assert!(host.0.messages[2].content.contains("declined"));
    }
}
