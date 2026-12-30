//! Output anomaly guard: what open-weight models do instead of answering, detected deterministically and
//! answered with one resample instead of accepting it.
//!
//! Ported from Ling-Harness's output-anomaly-guard: a reply is sanitised (orphan `</think>` tags, mojibake,
//! runs of blank lines), a tool call written as text is rebuilt into a real call, and a degenerate reply — no
//! visible answer, an announced action that never ran, repeated lines or characters, corrupted encoding — is
//! not pushed to the conversation but asked for again with a short hint. Every retry has its own small budget
//! per reply, so a model that keeps degenerating still ends the turn instead of looping.

use crate::calls::{parse_literal_calls, strip_literal_calls};
use crate::llm::{Message, ToolCall};
use regex::Regex;
use std::collections::HashMap;
use std::sync::OnceLock;

/// What the model is told when it announced a step and did not take it.
pub const HINT_PREMATURE: &str = "The previous response announced an action you were about to take (e.g. let me check ...) \
but then stopped without executing it. Regenerate: either issue that action through a standard tool call, or drop the \
announcement and give a complete, finished reply.";

/// What the model is told when it wrote a tool call as text and no structured call could be rebuilt.
pub const HINT_TOOLLIKE: &str = "The previous response set its finish reason to tool_calls (or wrote tool-call syntax as \
plain text) but emitted no structured tool call. Regenerate: keep plain text for remarks to the user only, and re-issue \
every executable action (shell commands, file reads/writes, searches) as a proper structured tool call.";

/// What the model is told when it produced no visible output.
pub const HINT_THINK_ONLY: &str = "[Your previous response had no visible output. Please continue and produce a user-visible response.]";

/// What the model is told when its reply repeats itself.
pub const HINT_REPETITION: &str = "The previous response repeats the same phrase over and over and adds no new information. \
Regenerate: give one clear, non-repeating reply; if an action is needed, issue it through a standard tool call. Do not loop \
the same sentence or word.";

/// What the model is told when its reply is mostly corrupted characters.
pub const HINT_ENCODING: &str = "The previous response contains corrupted characters — replacement characters or invalid \
byte sequences (mojibake). Regenerate using only valid, readable characters; do not output garbled or corrupted byte sequences.";

/// What the model is told when it hit the output limit while thinking and produced nothing visible.
pub const HINT_THINK_ONLY_LENGTH: &str = "[Your previous response hit the output token limit while thinking and produced \
no visible output. Stop reasoning and produce the user-visible result now — a short answer or a single tool call.]";

/// What the model is told for the one request whose reasoning is turned off.
pub const HINT_THINKING_OFF: &str = "[Reasoning is disabled for this one response: earlier attempts hit the output token \
limit without producing a visible result. Respond with the result directly now — a short final answer, or a single tool \
call if more input is needed.]";

/// A reply that is accepted with no visible content is stored with this instead of an empty string, because some
/// chat templates reject an assistant message with neither content nor calls.
pub const NO_CONTENT: &str = "(no content)";

/// What [check] decided for a reply.
#[derive(Debug, Clone, PartialEq)]
pub enum Check {
    /// Keep the (possibly sanitised/rebuilt) message and carry on.
    Accept,
    /// Do not push the reply: resample with this hint pushed as a note.
    Retry { hint: &'static str, tag: &'static str },
}

/// Per-reply retry budgets. A fresh one is made for each reply, so one degenerate reply cannot use up the
/// budget of the next.
#[derive(Debug, Default)]
pub struct Guard {
    silent: usize,
    toollike: usize,
    premature: usize,
    repetition: usize,
    thinking_only: usize,
    last_toollike_fingerprint: Option<String>,
}

impl Guard {
    pub fn new() -> Guard {
        Guard::default()
    }
}

// ---------------------------------------------------------------------------
// Sanitising
// ---------------------------------------------------------------------------

fn bad_chars_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"\u{FFFD}|\x00|Ã[\u{0080}-\u{00BF}]|Â[\u{0080}-\u{00BF}]|â€[\u{0080}-\u{00BF}\u{2018}-\u{2026}\u{2122}]|ð[\u{0080}-\u{00BF}]|ï¿½")
            .expect("bad-char regex")
    })
}

fn newline_run_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\n{7,}").expect("newline regex"))
}

/// Strips an orphan `</think>` close tag (one with no matching opener); paired tags are kept. Nested pairs are
/// tolerated by counting depth.
pub fn strip_orphan_think_close(text: &str) -> String {
    const OPEN: &str = "<think>";
    const CLOSE: &str = "</think>";
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    let mut i = 0usize;
    while i < text.len() {
        let rest = &text[i..];
        let open = rest.find(OPEN);
        let close = rest.find(CLOSE);
        match (open, close) {
            (None, None) => {
                out.push_str(rest);
                break;
            }
            (Some(o), None) => {
                out.push_str(&rest[..o]);
                out.push_str(OPEN);
                depth += 1;
                i += o + OPEN.len();
            }
            (Some(o), Some(c)) if o < c => {
                out.push_str(&rest[..o]);
                out.push_str(OPEN);
                depth += 1;
                i += o + OPEN.len();
            }
            (_, Some(c)) => {
                out.push_str(&rest[..c]);
                if depth > 0 {
                    depth -= 1;
                    out.push_str(CLOSE);
                }
                i += c + CLOSE.len();
            }
        }
    }
    out
}

/// Removes corrupted characters and orphan think tags, and collapses runs of 7+ newlines into one. Normal
/// markdown paragraphs (2–6 newlines) are left alone.
pub fn sanitize_text(text: &str) -> String {
    let unpaired = strip_orphan_think_close(text);
    let stripped = bad_chars_re().replace_all(&unpaired, "");
    newline_run_re().replace_all(&stripped, "\n").into_owned()
}

fn count_bad_chars(text: &str) -> usize {
    bad_chars_re().find_iter(text).count()
}

// ---------------------------------------------------------------------------
// Degenerate-reply detectors
// ---------------------------------------------------------------------------

fn nonempty_lines(text: &str) -> Vec<&str> {
    text.lines().filter(|l| !l.trim().is_empty()).collect()
}

/// How many times the most frequent non-empty line repeats.
pub fn max_line_repetition(text: &str) -> usize {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut max = 0;
    for line in nonempty_lines(text) {
        let n = counts.entry(line).or_default();
        *n += 1;
        max = max.max(*n);
    }
    max
}

/// The largest share of `text` taken by one repeated line (count >= 2), counting characters.
pub fn repeated_line_ratio(text: &str) -> f64 {
    let total = text.chars().count();
    if total == 0 {
        return 0.0;
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for line in nonempty_lines(text) {
        *counts.entry(line).or_default() += 1;
    }
    let mut max = 0.0f64;
    for (line, count) in counts {
        if count < 2 {
            continue;
        }
        let ratio = (line.chars().count() * count) as f64 / total as f64;
        if ratio > max {
            max = ratio;
        }
    }
    max
}

fn is_line_repetition(text: &str) -> bool {
    max_line_repetition(text) > 10 && repeated_line_ratio(text) > 0.2
}

/// A non-alphanumeric character repeated 50+ times in a row, except `-`, `=` and `/` (normal separators).
pub fn detect_repeated_char_run(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let mut j = i + 1;
        while j < chars.len() && chars[j] == c {
            j += 1;
        }
        if j - i >= 50 && !c.is_whitespace() && !c.is_alphanumeric() && c != '_' && !"-=/".contains(c) {
            return true;
        }
        i = j;
    }
    false
}

/// A unit of 1–3 characters repeated 50+ times (at least 100 characters in a row): the common fingerprint of
/// spam that whole-line repetition cannot see.
pub fn detect_unit_run(text: &str) -> bool {
    let chars: Vec<char> = text.chars().collect();
    for start in 0..chars.len() {
        for unit in 1..=3usize {
            if start + unit * 50 > chars.len() {
                break;
            }
            let pattern = &chars[start..start + unit];
            // A whitespace run (indentation) or a divider of - = / is not spam: skip before scanning repeats.
            let ignorable = |c: char| c.is_whitespace() || c == '-' || c == '=' || c == '/';
            if pattern.iter().all(|c| ignorable(*c)) {
                continue;
            }
            let mut repeats = 1;
            let mut pos = start + unit;
            while pos + unit <= chars.len() && &chars[pos..pos + unit] == pattern {
                repeats += 1;
                pos += unit;
            }
            if repeats >= 50 && unit * repeats >= 100 {
                return true;
            }
        }
    }
    false
}

fn token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"[A-Za-z0-9_]+").expect("token regex"))
}

/// Word-level spam: a long reply whose vocabulary is tiny and dominated by one word.
pub fn detect_massive_repetition(text: &str) -> bool {
    if text.chars().count() < 10_000 {
        return false;
    }
    let tokens: Vec<&str> = token_re().find_iter(text).map(|m| m.as_str()).collect();
    if tokens.len() < 2000 {
        return false;
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    let mut total_chars = 0usize;
    for t in &tokens {
        *counts.entry(t).or_default() += 1;
        total_chars += t.chars().count();
    }
    let max_chars = counts.iter().map(|(t, c)| t.chars().count() * c).max().unwrap_or(0);
    let unique_ratio = counts.len() as f64 / tokens.len() as f64;
    unique_ratio < 0.2 && total_chars > 0 && max_chars as f64 / total_chars as f64 > 0.15
}

fn detect_encoding_heavy(bad_count: usize, sanitized_len: usize) -> bool {
    bad_count > 0 && (bad_count >= 5 || sanitized_len < 40)
}

fn toolcall_bracket_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)\[Tool call:\s*[a-zA-Z]").expect("toolcall bracket regex"))
}

fn toolcall_xml_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)</?tool_call\b").expect("toolcall xml regex"))
}

fn json_commands_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r#"(?i)["'](?:commands?|keystrokes)["']\s*:\s*["'\[{]"#).expect("json commands regex"))
}

/// Whether the reply looks like a tool call written as text: a `[Tool call: …]` marker, a `<tool_call>` tag, or a
/// JSON plan of commands that starts the reply.
pub fn detect_toolcall_like(text: &str, _thinking: &str) -> bool {
    let visible = without_fences(text);
    if toolcall_bracket_re().is_match(&visible) || toolcall_xml_re().is_match(&visible) {
        return true;
    }
    json_commands_re().is_match(text) && (text.trim_start().starts_with('{') || text.trim_start().starts_with('['))
}

/// The text with fenced code blocks removed: syntax shown as an example is not a tool call.
fn without_fences(text: &str) -> String {
    let mut out = String::new();
    let mut fenced = false;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            out.push_str(line);
        }
    }
    out
}

fn action_intent_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"(?i)(?:^|\n|[.!?]\s+)[ \t]*(?:now\s+)?(?:(?:let me|i need to|i should|i(?:'ll| will)|next,? i(?:'ll| will)?)\s+(?:also\s+|now\s+|first\s+)?(?:check|inspect|read|look|run|test|build|implement|modify|edit|write|create|fix|try|verify|investigate|remove)|(?:让我|我来|我需要|我应该|接下来我|我先|我会|我将)[ \t]*(?:先|现在|也)?[ \t]*(?:检查|查看|运行|测试|编辑|修改|写入|创建|修复|尝试|验证|查找|看看|删除))",
        )
        .expect("action intent regex")
    })
}

fn intent_tail_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)(?:let me|i need to|i should|i(?:'ll| will)|让我|我来|我需要|我应该|我会|我将)[^.!?\n。]{0,180}[.:。：]?\s*$")
            .expect("intent tail regex")
    })
}

/// Whether the reply stops right after announcing the next action, with no tool call to take it.
pub fn detect_premature_stop(text: &str) -> bool {
    if text.is_empty() || !action_intent_re().is_match(text) {
        return false;
    }
    text.ends_with(':') || text.ends_with('：') || text.ends_with("...") || text.ends_with('…') || intent_tail_re().is_match(text)
}

/// A short line for the screen when a reply is asked for again, by detector tag.
pub fn notice_for(tag: &str) -> &'static str {
    match tag {
        "toollike-guided" => "The model wrote a tool call as text; asking it again.",
        "think-only-guided" | "think-only-silent" => "The model sent no visible answer; asking it again.",
        "premature-guided" => "The model announced a next step without taking it; asking it to act.",
        "encoding-heavy-guided" => "The model's reply was corrupted; asking it again.",
        "line-r2-silent" | "reason-r2-silent" | "unit-run-silent" | "repeat-char-guided" | "massive-rep-guided" => {
            "The model's reply repeated itself; asking it again."
        }
        _ => "Asking the model again.",
    }
}

fn fingerprint(text: &str) -> String {
    let mut hash: u32 = 5381;
    for c in text.chars() {
        hash = hash.wrapping_shl(5).wrapping_add(hash).wrapping_add(c as u32);
    }
    format!("{}:{hash:x}", text.chars().count())
}

fn rebuild_literal(message: &mut Message, known: &dyn Fn(&str) -> bool) -> bool {
    let (calls, remainder) = parse_literal_calls(&message.content);
    let complete: Vec<_> = calls.into_iter().filter(|c| c.complete && !c.name.is_empty()).collect();
    // Only rebuild frames naming a real tool: a prose example of the syntax must not execute.
    if complete.is_empty() || !complete.iter().all(|c| known(&c.name)) {
        return false;
    }
    let calls: Vec<ToolCall> = complete
        .into_iter()
        .enumerate()
        .map(|(i, c)| ToolCall { id: format!("call_guard_{i}_{}", crate::util::random_hex(8)), name: c.name, arguments: c.arguments.to_string() })
        .collect();
    message.tool_calls = calls;
    message.content = remainder;
    true
}

/// Whether `BLA_ANOMALY_OBSERVE` turns the guard into a logger: it reports what it would have done and leaves the
/// reply alone.
fn observe_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "on" | "yes"))
}

fn observe_enabled() -> bool {
    observe_on(std::env::var("BLA_ANOMALY_OBSERVE").ok().as_deref())
}

/// What the guard would do with this reply, without changing it: `None` when it would accept as-is.
pub fn observe_tag(message: &Message, finish: &str) -> Option<&'static str> {
    observe_tag_known(message, finish, &|_| true)
}

fn observe_tag_known(message: &Message, finish: &str, known: &dyn Fn(&str) -> bool) -> Option<&'static str> {
    let mut probe = message.clone();
    let mut guard = Guard::new();
    match check_inner(&mut probe, finish, &mut guard, known) {
        Check::Retry { tag, .. } => Some(tag),
        Check::Accept if probe.content != message.content => Some("sanitized"),
        Check::Accept => None,
    }
}

/// Checks one finished reply, sanitising it in place and rebuilding literal tool calls where possible.
/// `finish` is the provider's finish reason ("stop", "tool_calls", …). Does nothing for "cancelled", "error" or
/// "length" (the turn loop handles those itself). With `BLA_ANOMALY_OBSERVE=1` it logs the tag and changes nothing.
pub fn check(message: &mut Message, finish: &str, guard: &mut Guard) -> Check {
    check_known(message, finish, guard, &|_| true)
}

/// As [check], but literal tool-call frames are rebuilt only when every call names a tool in `known`.
pub fn check_known(message: &mut Message, finish: &str, guard: &mut Guard, known: &dyn Fn(&str) -> bool) -> Check {
    if observe_enabled() {
        if let Some(tag) = observe_tag_known(message, finish, known) {
            eprintln!("[output-anomaly][observe] tag={tag} finish={finish} preview={:?}", crate::util::clip(&message.content, 120));
        }
        return Check::Accept;
    }
    check_inner(message, finish, guard, known)
}

fn check_inner(message: &mut Message, finish: &str, guard: &mut Guard, known: &dyn Fn(&str) -> bool) -> Check {
    if matches!(finish, "cancelled" | "error" | "aborted" | "length") {
        return Check::Accept;
    }
    let is_tool = !message.tool_calls.is_empty();
    let original = if message.reasoning.is_empty() { message.content.clone() } else { format!("{}\n{}", message.content, message.reasoning) };
    let bad_count = count_bad_chars(&original);

    if !is_tool {
        if matches!(finish, "tool_calls" | "toolUse" | "function_call") || detect_toolcall_like(&message.content, &message.reasoning) {
            // Rebuild from the raw text first: sanitising would alter literal arguments (newlines, mojibake, think tags).
            if rebuild_literal(message, known) {
                message.content = sanitize_text(&message.content);
                return Check::Accept;
            }
            let fp = fingerprint(&message.content);
            let similar = guard.last_toollike_fingerprint.as_deref() == Some(fp.as_str());
            if similar || guard.toollike >= 2 {
                let stripped = strip_literal_calls(&message.content);
                let cleaned = sanitize_text(if stripped != message.content { &stripped } else { &message.content });
                message.content = cleaned;
                return Check::Accept;
            }
            guard.toollike += 1;
            guard.last_toollike_fingerprint = Some(fp);
            return Check::Retry { hint: HINT_TOOLLIKE, tag: "toollike-guided" };
        }
        message.content = sanitize_text(&message.content);
        let surfaces = if message.reasoning.is_empty() { message.content.clone() } else { format!("{}\n{}", message.content, message.reasoning) };
        if finish == "stop" && message.content.trim().is_empty() {
            if !message.reasoning.trim().is_empty() {
                if guard.thinking_only < 1 {
                    guard.thinking_only += 1;
                    return Check::Retry { hint: HINT_THINK_ONLY, tag: "think-only-guided" };
                }
                if guard.silent < 1 {
                    guard.silent += 1;
                    return Check::Retry { hint: HINT_THINK_ONLY, tag: "think-only-silent" };
                }
                message.content = NO_CONTENT.into();
                return Check::Accept;
            }
            // A truly empty reply is handled by the turn loop's own nudge.
            return Check::Accept;
        }
        if finish == "stop" && detect_premature_stop(&message.content) {
            if guard.premature < 1 {
                guard.premature += 1;
                return Check::Retry { hint: HINT_PREMATURE, tag: "premature-guided" };
            }
        }
        if finish == "stop" {
            if detect_encoding_heavy(bad_count, message.content.chars().count()) {
                if guard.repetition < 1 {
                    guard.repetition += 1;
                    return Check::Retry { hint: HINT_ENCODING, tag: "encoding-heavy-guided" };
                }
            } else if detect_unit_run(&surfaces) {
                if guard.silent < 1 {
                    guard.silent += 1;
                    return Check::Retry { hint: HINT_REPETITION, tag: "unit-run-silent" };
                }
            } else if is_line_repetition(&message.content) {
                if guard.silent < 1 {
                    guard.silent += 1;
                    return Check::Retry { hint: HINT_REPETITION, tag: "line-r2-silent" };
                }
            } else if is_line_repetition(&message.reasoning) {
                if guard.silent < 1 {
                    guard.silent += 1;
                    return Check::Retry { hint: HINT_REPETITION, tag: "reason-r2-silent" };
                }
            }
        }
        return Check::Accept;
    }

    message.content = sanitize_text(&message.content);
    let surfaces = if message.reasoning.is_empty() { message.content.clone() } else { format!("{}\n{}", message.content, message.reasoning) };
    if detect_repeated_char_run(&message.content) {
        if guard.repetition < 1 {
            guard.repetition += 1;
            return Check::Retry { hint: HINT_REPETITION, tag: "repeat-char-guided" };
        }
    } else if detect_encoding_heavy(bad_count, message.content.chars().count()) {
        if guard.repetition < 1 {
            guard.repetition += 1;
            return Check::Retry { hint: HINT_ENCODING, tag: "encoding-heavy-guided" };
        }
    } else if detect_massive_repetition(&message.content) {
        if guard.repetition < 1 {
            guard.repetition += 1;
            return Check::Retry { hint: HINT_REPETITION, tag: "massive-rep-guided" };
        }
    } else if detect_unit_run(&surfaces) {
        if guard.silent < 1 {
            guard.silent += 1;
            return Check::Retry { hint: HINT_REPETITION, tag: "unit-run-silent" };
        }
    } else if is_line_repetition(&message.content) {
        if guard.silent < 1 {
            guard.silent += 1;
            return Check::Retry { hint: HINT_REPETITION, tag: "line-r2-silent" };
        }
    } else if is_line_repetition(&message.reasoning) {
        if guard.silent < 1 {
            guard.silent += 1;
            return Check::Retry { hint: HINT_REPETITION, tag: "reason-r2-silent" };
        }
    }
    Check::Accept
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn reply(content: &str) -> Message {
        Message::assistant_text(content)
    }

    #[test]
    fn sanitize_strips_orphan_think_close_and_keeps_pairs() {
        assert_eq!(sanitize_text("hello</think> world"), "hello world");
        assert_eq!(sanitize_text("<think>plan</think>answer"), "<think>plan</think>answer");
        assert_eq!(sanitize_text("a\n\nb"), "a\n\nb", "normal markdown paragraphs stay");
        assert_eq!(sanitize_text(&format!("a{}b", "\n".repeat(12))), "a\nb");
    }

    #[test]
    fn sanitize_strips_mojibake_and_null() {
        assert_eq!(sanitize_text("ok\u{FFFD}"), "ok");
        assert_eq!(sanitize_text("cafÃ©"), "caf");
        assert_eq!(sanitize_text("a\0b"), "ab");
    }

    #[test]
    fn line_repetition_needs_many_lines_and_a_large_share() {
        let spam = "same line\n".repeat(20);
        assert!(max_line_repetition(&spam) == 20);
        assert!(repeated_line_ratio(&spam) > 0.2);
        let normal = (0..20).map(|i| format!("line {i}")).collect::<Vec<_>>().join("\n");
        assert!(!is_line_repetition(&normal));
        assert!(!is_line_repetition("only one line\nonly one line"));
    }

    #[test]
    fn unit_run_and_char_run_detect_spam_but_not_dividers() {
        assert!(detect_unit_run(&"hmm".repeat(60)));
        assert!(detect_repeated_char_run(&"*".repeat(60)));
        assert!(!detect_repeated_char_run(&"-".repeat(100)), "a divider is not spam");
        assert!(!detect_unit_run(&"a normal sentence with words."));
    }

    #[test]
    fn premature_stop_detects_announced_action() {
        assert!(detect_premature_stop("I'll check the tests now."));
        assert!(detect_premature_stop("Let me look at the parser:"));
        assert!(!detect_premature_stop("The parser is in src/calls.rs and it works."));
        assert!(!detect_premature_stop("Let me explain how this function works. It parses the arguments and returns a value."));
    }

    #[test]
    fn toollike_detection_matches_markers_only() {
        assert!(detect_toolcall_like("[Tool call: bash]", ""));
        assert!(detect_toolcall_like("text <tool_call>", ""));
        assert!(detect_toolcall_like(r#"{"commands":[{"keystrokes":"ls"}]}"#, ""));
        assert!(!detect_toolcall_like(r#"The field "commands": [] is documented here."#, ""));
    }

    #[test]
    fn a_literal_tool_call_is_rebuilt_and_prose_kept() {
        let mut m = reply("Let me write it.\n<tool_call>Write\n<arg_key>path</arg_key>\n<arg_value>/tmp/x</arg_value>\n<arg_key>content</arg_key>\n<arg_value>{\"a\": 1}</arg_value>\n</tool_call>");
        let mut guard = Guard::new();
        assert_eq!(check(&mut m, "tool_calls", &mut guard), Check::Accept);
        assert_eq!(m.tool_calls.len(), 1);
        assert_eq!(m.tool_calls[0].name, "Write");
        let args: serde_json::Value = serde_json::from_str(&m.tool_calls[0].arguments).unwrap();
        assert_eq!(args, json!({"path": "/tmp/x", "content": {"a": 1}}));
        assert_eq!(m.content, "Let me write it.");
    }

    #[test]
    fn an_unclosed_literal_frame_is_retried_then_stripped() {
        let raw = "I will do it.\n<tool_call>Write\n<arg_key>path</arg_key>\n<arg_value>/tmp/x";
        let mut m = reply(raw);
        let mut guard = Guard::new();
        assert!(matches!(check(&mut m, "tool_calls", &mut guard), Check::Retry { tag: "toollike-guided", .. }));
        // The retry reproduced the same frame verbatim: retrying again would only get the same bytes back,
        // so the frame is stripped and the prose kept.
        let mut m = reply(raw);
        assert_eq!(check(&mut m, "tool_calls", &mut guard), Check::Accept);
        assert_eq!(m.content, "I will do it.", "the bare frame does not stay in the conversation");
        assert!(m.tool_calls.is_empty());
    }

    #[test]
    fn a_repeated_reply_is_retried_once_then_accepted() {
        let spam = "the same line\n".repeat(20);
        let mut guard = Guard::new();
        let mut m = reply(&spam);
        assert!(matches!(check(&mut m, "stop", &mut guard), Check::Retry { tag: "line-r2-silent", .. }));
        let mut m = reply(&spam);
        assert_eq!(check(&mut m, "stop", &mut guard), Check::Accept);
    }

    #[test]
    fn think_only_reply_is_retried_then_gets_a_placeholder() {
        let mut guard = Guard::new();
        let mut m = Message { role: "assistant".into(), reasoning: "thinking".into(), ..Default::default() };
        assert!(matches!(check(&mut m, "stop", &mut guard), Check::Retry { tag: "think-only-guided", .. }));
        let mut m = Message { role: "assistant".into(), reasoning: "thinking".into(), ..Default::default() };
        assert!(matches!(check(&mut m, "stop", &mut guard), Check::Retry { tag: "think-only-silent", .. }));
        let mut m = Message { role: "assistant".into(), reasoning: "thinking".into(), ..Default::default() };
        assert_eq!(check(&mut m, "stop", &mut guard), Check::Accept);
        assert_eq!(m.content, NO_CONTENT);
    }

    #[test]
    fn corrupted_reply_is_retried_with_encoding_hint() {
        let mut guard = Guard::new();
        let mut m = reply("ok \u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD}\u{FFFD} done");
        assert!(matches!(check(&mut m, "stop", &mut guard), Check::Retry { hint: HINT_ENCODING, .. }));
    }

    #[test]
    fn thinking_that_mentions_tool_syntax_does_not_discard_a_normal_answer() {
        assert!(!detect_toolcall_like("The parser is in src/calls.rs.", "I could write <tool_call> here"));
        assert!(detect_toolcall_like("Let me run it.\n<tool_call>", ""));
    }

    #[test]
    fn indentation_and_dividers_are_not_spam() {
        assert!(!detect_unit_run(&" ".repeat(200)));
        assert!(!detect_unit_run(&"-".repeat(120)));
        assert!(!detect_unit_run(&"=".repeat(120)));
        assert!(detect_unit_run(&"hmm".repeat(60)));
    }

    #[test]
    fn an_unknown_or_fenced_literal_frame_is_not_executed() {
        let text = "<tool_call>NoSuchTool\n<arg_key>x</arg_key>\n<arg_value>1</arg_value>\n</tool_call>";
        let mut m = reply(text);
        let mut guard = Guard::new();
        let known = |name: &str| name == "Write";
        let got = check_known(&mut m, "tool_calls", &mut guard, &known);
        assert!(matches!(got, Check::Retry { .. }));
        assert!(m.tool_calls.is_empty(), "unknown tool is not rebuilt");
        let fenced = "```\n<tool_call>Write\n<arg_key>path</arg_key>\n<arg_value>/tmp/x</arg_value>\n</tool_call>\n```";
        let mut m = reply(fenced);
        let mut guard = Guard::new();
        let _ = check_known(&mut m, "stop", &mut guard, &|_| true);
        assert!(m.tool_calls.is_empty(), "a fenced example is not rebuilt");
    }

    #[test]
    fn sanitising_does_not_corrupt_literal_tool_arguments() {
        let value = "line1\n\n\n\n\n\n\n\nline2</think>";
        let text = format!("<tool_call>Write\n<arg_key>content</arg_key>\n<arg_value>{value}</arg_value>\n</tool_call>");
        let mut m = reply(&text);
        let mut guard = Guard::new();
        assert_eq!(check_known(&mut m, "tool_calls", &mut guard, &|_| true), Check::Accept);
        assert_eq!(m.tool_calls.len(), 1);
        let args: serde_json::Value = serde_json::from_str(&m.tool_calls[0].arguments).unwrap();
        assert_eq!(args["content"], value, "the literal value reaches the tool unchanged");
    }

    #[test]
    fn observe_reports_the_tag_without_changing_the_reply() {
        assert!(observe_on(Some("1")) && observe_on(Some("true")) && !observe_on(Some("0")) && !observe_on(None));
        let spam = "the same line\n".repeat(20);
        let m = reply(&spam);
        assert_eq!(observe_tag(&m, "stop"), Some("line-r2-silent"));
        assert_eq!(observe_tag(&reply("fine"), "stop"), None);
        assert_eq!(observe_tag(&reply("ok</think> done"), "stop"), Some("sanitized"));
        let mut m = reply("ok</think> done");
        let mut guard = Guard::new();
        let _ = check(&mut m, "stop", &mut guard);
        assert_eq!(m.content, "ok done", "the normal path still sanitises");
    }

    #[test]
    fn length_and_cancelled_replies_are_left_to_the_loop() {
        let mut guard = Guard::new();
        let spam = "the same line\n".repeat(20);
        let mut m = reply(&spam);
        assert_eq!(check(&mut m, "length", &mut guard), Check::Accept);
        let mut m = reply(&spam);
        assert_eq!(check(&mut m, "cancelled", &mut guard), Check::Accept);
    }
}
