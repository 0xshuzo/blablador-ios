//! Reading what the model asked for, forgivingly: tool names it got slightly wrong, arguments in a code fence, and
//! calls written as text when the server's tool parser missed them.

use crate::tool::Tool;
use serde_json::Value;
use std::sync::Arc;

/// The tool a model meant: open models write `Read`, `functions.read`, `default_api:read` or Claude
/// Code's names (`str_replace`, `Bash`) as often as the exact one.
pub fn find_tool(tools: &[Arc<dyn Tool>], name: &str) -> Option<Arc<dyn Tool>> {
    let bare = bare_name(name);
    let exact = |n: &str| tools.iter().find(|t| t.name() == n).cloned();
    let folded = |n: &str| tools.iter().find(|t| t.name().eq_ignore_ascii_case(n)).cloned();
    let alias = alias(bare);
    exact(name).or_else(|| exact(bare)).or_else(|| folded(bare)).or_else(|| if alias.is_empty() { None } else { exact(alias) })
}

pub fn bare_name(name: &str) -> &str {
    name.trim().rsplit(['.', ':', '/']).next().unwrap_or(name).trim()
}

/// The name of the tool `find_tool` would run, for judging a call in the history without the tools at hand.
pub fn meant_tool(name: &str) -> String {
    let bare = bare_name(name);
    match alias(bare) {
        "" => bare.to_ascii_lowercase(),
        known => known.to_string(),
    }
}

fn alias(bare: &str) -> &'static str {
    match bare.to_ascii_lowercase().as_str() {
        "str_replace" | "str_replace_editor" | "multiedit" | "edit_file" | "replace" => "edit",
        "read_file" | "view" | "cat" | "open" => "read",
        "write_file" | "create_file" | "create" => "write",
        "shell" | "run" | "run_command" | "execute" | "terminal" | "exec" => "bash",
        "search" | "rg" | "ripgrep" | "search_files" | "grep_search" => "grep",
        "find" | "find_files" | "list_files" | "ls" => "glob",
        "todowrite" | "todo_write" | "todo" => "update_plan",
        "taskcreate" | "task_create" => "task_create",
        "taskget" | "task_get" => "task_get",
        "taskupdate" | "task_update" => "task_update",
        "tasklist" | "task_list" => "task_list",
        "websearch" => "web_search",
        "webfetch" | "fetch" => "read_page",
        "auditspec" | "audit_spec" => "AuditSpec",
        "subagentlist" | "subagent_list" => "job_status",
        "taskstop" | "task_stop" => "bash_kill",
        "messageagent" | "message_agent" => "send_message",
        _ => "",
    }
}

/// Tool arguments as a JSON object, forgiving what open models get wrong: an empty string, a code
/// fence around the JSON, text after it, or the object sent as a JSON string.
pub fn parse_arguments(raw: &str) -> Result<Value, String> {
    let text = raw.trim();
    if text.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    let first_err = match serde_json::from_str::<Value>(text) {
        Ok(Value::String(inner)) => return parse_arguments(&inner),
        Ok(v @ Value::Object(_)) => return Ok(v),
        Ok(other) => return Err(format!("expected an object, got {other}")),
        Err(e) => e.to_string(),
    };
    let unfenced = text.trim_start_matches("```json").trim_start_matches("```").trim_end_matches("```").trim();
    if let Some(start) = unfenced.find('{') {
        // The first complete object: anything the model wrote after it is dropped.
        let mut stream = serde_json::Deserializer::from_str(&unfenced[start..]).into_iter::<Value>();
        if let Some(Ok(v @ Value::Object(_))) = stream.next() {
            return Ok(v);
        }
    }
    Err(first_err)
}

/// Tool calls the model wrote as text, because the server's tool parser missed them: `<tool_call>` blocks holding
/// `{"name": …, "arguments": …}` (Hermes, Qwen) or `<function=name><parameter=key>value</parameter></function>`
/// (Qwen3-Coder). Only when every block is well formed and names a tool that `known` accepts; returns the calls and
/// the text without them. Anything less is left as text: a model explaining the format must not set off a call.
pub fn calls_in_text(text: &str, known: impl Fn(&str) -> bool) -> Option<(Vec<crate::llm::ToolCall>, String)> {
    const OPEN: &str = "<tool_call>";
    const CLOSE: &str = "</tool_call>";
    let fences = fenced_ranges(text);
    let inside_fence = |at: usize| fences.iter().any(|(start, end)| at >= *start && at < *end);
    let mut calls = Vec::new();
    let mut rest = String::new();
    let mut pos = 0usize;
    loop {
        let mut search = pos;
        let open = loop {
            match text[search..].find(OPEN).map(|i| search + i) {
                None => break None,
                Some(at) if inside_fence(at) => search = at + OPEN.len(),
                Some(at) => break Some(at),
            }
        };
        let Some(open) = open else {
            rest.push_str(&text[pos..]);
            break;
        };
        rest.push_str(&text[pos..open]);
        let after = &text[open + OPEN.len()..];
        // The last block may lack its closing tag when the reply ends with it.
        let (inside, next_start) = match after.find(CLOSE) {
            Some(end) => (&after[..end], open + OPEN.len() + end + CLOSE.len()),
            None => (after, text.len()),
        };
        let (name, arguments) = text_call(inside.trim())?;
        if !known(&name) {
            return None;
        }
        calls.push(crate::llm::ToolCall { id: format!("call_{}_{}", calls.len(), crate::util::random_hex(8)), name, arguments: arguments.to_string() });
        pos = next_start;
    }
    (!calls.is_empty()).then(|| (calls, rest.trim().to_string()))
}

/// One block's tool name and arguments, in either form.
fn text_call(block: &str) -> Option<(String, Value)> {
    if let Some(body) = block.strip_prefix("<function=") {
        let (name, mut body) = body.split_once('>')?;
        let mut arguments = serde_json::Map::new();
        while let Some(at) = body.find("<parameter=") {
            let (key, after) = body[at + "<parameter=".len()..].split_once('>')?;
            let end = after.find("</parameter>")?;
            let raw = after[..end].strip_prefix('\n').unwrap_or(&after[..end]);
            let raw = raw.strip_suffix('\n').unwrap_or(raw);
            // Numbers, flags, lists and objects come as their JSON text; everything else is a string.
            let value = match serde_json::from_str::<Value>(raw.trim()) {
                Ok(v) if !v.is_string() && !v.is_null() => v,
                _ => Value::from(raw),
            };
            arguments.insert(key.trim().to_string(), value);
            body = &after[end + "</parameter>".len()..];
        }
        return Some((name.trim().to_string(), Value::Object(arguments)));
    }
    let v = parse_arguments(block).ok()?;
    let name = v["name"].as_str()?.trim().to_string();
    let arguments = match &v["arguments"] {
        Value::String(s) => parse_arguments(s).ok()?,
        Value::Null => Value::Object(Default::default()),
        o @ Value::Object(_) => o.clone(),
        _ => return None,
    };
    Some((name, arguments))
}

/// One literal tool-call frame written as text in the Hermes/Qwen form:
/// `<tool_call>Name<arg_key>k</arg_key><arg_value>v</arg_value>…</tool_call>`.
#[derive(Debug, Clone, PartialEq)]
pub struct LiteralCall {
    pub name: String,
    pub arguments: Value,
    /// The frame is closed and every argument ended properly; a frame cut off mid-value is not runnable.
    pub complete: bool,
}

/// Parses every literal tool-call frame in `text`. Returns the calls and the text outside the frames (the model's
/// ordinary prose before and after them). A frame that is not closed is returned incomplete and dropped from the
/// remainder, so a retry cannot leave raw frame text in the conversation.
pub fn parse_literal_calls(text: &str) -> (Vec<LiteralCall>, String) {
    const OPEN: &str = "<tool_call>";
    const CLOSE: &str = "</tool_call>";
    if text.is_empty() {
        return (Vec::new(), String::new());
    }
    // Frames inside a fenced code block are documentation/examples, not tool calls.
    let fences = fenced_ranges(text);
    let inside_fence = |at: usize| fences.iter().any(|(start, end)| at >= *start && at < *end);
    let mut calls = Vec::new();
    let mut parts: Vec<&str> = Vec::new();
    let mut pos = 0usize;
    loop {
        let mut search = pos;
        let open = loop {
            match text[search..].find(OPEN).map(|i| search + i) {
                None => break None,
                Some(at) if inside_fence(at) => search = at + OPEN.len(),
                Some(at) => break Some(at),
            }
        };
        let Some(open) = open else {
            parts.push(&text[pos..]);
            break;
        };
        parts.push(&text[pos..open]);
        let body_start = open + OPEN.len();
        let Some(close) = text[body_start..].find(CLOSE).map(|i| body_start + i) else {
            calls.push(LiteralCall { name: String::new(), arguments: Value::Object(Default::default()), complete: false });
            break;
        };
        calls.push(parse_frame(&text[body_start..close]));
        pos = close + CLOSE.len();
    }
    let remainder = parts.iter().map(|p| p.trim()).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n");
    (calls, remainder)
}

/// Byte ranges of triple-backtick fenced code blocks.
fn fenced_ranges(text: &str) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    let mut start: Option<usize> = None;
    let mut offset = 0usize;
    for line in text.split_inclusive('\n') {
        if line.trim_start().starts_with("```") {
            if let Some(s) = start.take() {
                ranges.push((s, offset + line.len()));
            } else {
                start = Some(offset);
            }
        }
        offset += line.len();
    }
    if let Some(s) = start {
        ranges.push((s, text.len()));
    }
    ranges
}

/// The text without any literal tool-call frames (the fallback when a frame cannot be rebuilt).
pub fn strip_literal_calls(text: &str) -> String {
    parse_literal_calls(text).1
}

fn skip_ws(text: &str, mut pos: usize) -> usize {
    while let Some(c) = text[pos..].chars().next() {
        if c.is_whitespace() {
            pos += c.len_utf8();
        } else {
            break;
        }
    }
    pos
}

fn parse_frame(body: &str) -> LiteralCall {
    const KEY_OPEN: &str = "<arg_key>";
    const KEY_CLOSE: &str = "</arg_key>";
    const VAL_OPEN: &str = "<arg_value>";
    const VAL_CLOSE: &str = "</arg_value>";
    let start = skip_ws(body, 0);
    let mut end = start;
    for (i, c) in body[start..].char_indices() {
        let ok = if i == 0 { c.is_ascii_alphabetic() || c == '_' } else { c.is_ascii_alphanumeric() || c == '_' || c == '.' };
        if ok {
            end = start + i + c.len_utf8();
        } else {
            break;
        }
    }
    if end == start {
        return LiteralCall { name: String::new(), arguments: Value::Object(Default::default()), complete: false };
    }
    let name = body[start..end].to_string();
    let mut args = serde_json::Map::new();
    let mut cursor = skip_ws(body, end);
    loop {
        if !body[cursor..].starts_with(KEY_OPEN) {
            break;
        }
        let key_start = skip_ws(body, cursor + KEY_OPEN.len());
        let Some(key_end) = body[key_start..].find(KEY_CLOSE).map(|i| key_start + i) else {
            return LiteralCall { name, arguments: Value::Object(args), complete: false };
        };
        let key = body[key_start..key_end].trim().to_string();
        if key.is_empty() {
            return LiteralCall { name, arguments: Value::Object(args), complete: false };
        }
        cursor = skip_ws(body, key_end + KEY_CLOSE.len());
        if !body[cursor..].starts_with(VAL_OPEN) {
            return LiteralCall { name, arguments: Value::Object(args), complete: false };
        }
        let val_start = cursor + VAL_OPEN.len();
        let value_close = body[val_start..].find(VAL_CLOSE).map(|i| val_start + i);
        let next_key = body[val_start..].find(KEY_OPEN).map(|i| val_start + i);
        // The closing tag is authoritative: a literal "<arg_key>" inside the value is data, not the next key.
        let (val_end, next_cursor, closed) = match (value_close, next_key) {
            (Some(close), _) => (close, skip_ws(body, close + VAL_CLOSE.len()), true),
            (None, Some(next)) => (next, next, false),
            (None, None) => (body.len(), body.len(), false),
        };
        let raw = &body[val_start..val_end];
        let trimmed = raw.trim();
        // JSON objects/arrays stay their JSON value; anything else is the string as written.
        let value = if trimmed.starts_with('{') || trimmed.starts_with('[') {
            serde_json::from_str::<Value>(trimmed).unwrap_or_else(|_| Value::String(raw.to_string()))
        } else {
            Value::String(raw.to_string())
        };
        args.insert(key, value);
        cursor = next_cursor;
        if !closed {
            return LiteralCall { name, arguments: Value::Object(args), complete: false };
        }
    }
    let complete = body[cursor..].trim().is_empty();
    LiteralCall { name, arguments: Value::Object(args), complete }
}

#[cfg(test)]
mod literal_tests {
    use super::*;

    #[test]
    fn an_arg_value_containing_an_arg_key_tag_is_data() {
        let text = "<tool_call>Write<arg_key>path</arg_key><arg_value>/tmp/x</arg_value><arg_key>content</arg_key><arg_value>a <arg_key>inner</arg_key> b</arg_value></tool_call>";
        let (calls, rest) = parse_literal_calls(text);
        assert_eq!(calls.len(), 1);
        assert!(calls[0].complete, "the closing tag is authoritative");
        assert_eq!(calls[0].arguments["content"], "a <arg_key>inner</arg_key> b");
        assert!(rest.is_empty());
    }

    #[test]
    fn frames_inside_a_fenced_block_are_not_tool_calls() {
        let text = "Example:\n```\n<tool_call>Write<arg_key>path</arg_key><arg_value>/tmp/x</arg_value></tool_call>\n```\nDone.";
        let (calls, rest) = parse_literal_calls(text);
        assert!(calls.is_empty());
        assert_eq!(rest, text.trim());
    }
}
