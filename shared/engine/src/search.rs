//! `glob` and `grep`: finding files and text without going through bash, as Claude Code does.
//!
//! A model that searches through bash writes `find . -name` and `grep -r` that wander into `target/`
//! and `node_modules/`, flood the context and need a permission prompt each. These two walk the tree
//! the way git sees it (`.gitignore` respected, hidden folders skipped), are read-only (so they run
//! in parallel and in careful mode), and cap what they return with a note saying how to narrow it.

use crate::place::Place;
use crate::tool::{Kind, Tool, ToolCtx, ToolOutput};
use crate::util;
use regex::RegexBuilder;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

const GLOB_LIMIT: usize = 200;
const GREP_DEFAULT_LIMIT: usize = 250;
const GREP_BYTES: usize = 50 * 1024;
const MAX_SEARCHED_FILE: u64 = 5 * 1024 * 1024;

fn root(place: &dyn Place, args: &Value, ctx: &ToolCtx) -> Result<PathBuf, String> {
    let given = args["path"].as_str().filter(|p| !p.trim().is_empty()).unwrap_or(".");
    let path = place.resolve(ctx.cwd, given);
    if place.exists(&path) {
        Ok(path)
    } else {
        Err(format!("{given} doesn't exist."))
    }
}

/// Files under `root` the way git sees them, newest first, optionally only those matching `globs`.
fn walk(place: &dyn Place, root: &Path, globs: &[&str]) -> Result<Vec<PathBuf>, String> {
    let mut files = place.walk(root, globs)?;
    files.sort_by_key(|(_, at)| std::cmp::Reverse(*at));
    Ok(files.into_iter().map(|(f, _)| f).collect())
}

/// Relative to the working directory when inside it, always with forward slashes (Windows takes them too,
/// and the model then sees one kind of path everywhere).
fn shown(path: &Path, cwd: &Path) -> String {
    let text = path.strip_prefix(cwd).unwrap_or(path).display().to_string();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text
    }
}

/// `{a,b}` and `**` patterns; a pattern without a slash matches at any depth, as in .gitignore.
fn glob_patterns(pattern: &str) -> Vec<String> {
    let p = pattern.trim().trim_start_matches("./");
    if p.contains('/') {
        vec![p.to_string()]
    } else {
        vec![format!("**/{p}")]
    }
}

pub struct Glob(pub Arc<dyn Place>);

impl Tool for Glob {
    fn name(&self) -> &str {
        "glob"
    }
    fn description(&self) -> &str {
        "Find files by name pattern, such as \"**/*.rs\" or \"src/**/*.{ts,tsx}\". Ignores what .gitignore ignores and hidden folders. Newest first, at most 200. Use this instead of find or ls -R."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {
            "pattern": {"type": "string", "description": "Glob pattern; one without a slash matches at any depth"},
            "path": {"type": "string", "description": "Folder to search in, default the working directory"}
        }, "required": ["pattern"]})
    }
    fn kind(&self, _args: &Value) -> Kind {
        Kind::Read
    }
    fn subject(&self, args: &Value) -> Option<String> {
        Some(args["path"].as_str().unwrap_or(".").to_string())
    }
    fn summary(&self, args: &Value) -> String {
        args["pattern"].as_str().unwrap_or_default().to_string()
    }
    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        let Some(pattern) = args["pattern"].as_str().filter(|p| !p.trim().is_empty()) else { return ToolOutput::err("Give a pattern.") };
        let root = match root(self.0.as_ref(), args, ctx) {
            Ok(r) => r,
            Err(e) => return ToolOutput::err(e),
        };
        let patterns = glob_patterns(pattern);
        let refs: Vec<&str> = patterns.iter().map(String::as_str).collect();
        let files = match walk(self.0.as_ref(), &root, &refs) {
            Ok(f) => f,
            Err(e) => return ToolOutput::err(e),
        };
        if files.is_empty() {
            return ToolOutput::ok(format!("No files match {pattern}."));
        }
        let total = files.len();
        let mut out: Vec<String> = files.iter().take(GLOB_LIMIT).map(|f| shown(f, ctx.cwd)).collect();
        if total > GLOB_LIMIT {
            out.push(format!("[{total} files match; showing the {GLOB_LIMIT} newest. Narrow the pattern or the path.]"));
        }
        ToolOutput::ok(out.join("\n"))
    }
}

pub struct Grep(pub Arc<dyn Place>);

impl Tool for Grep {
    fn name(&self) -> &str {
        "grep"
    }
    fn description(&self) -> &str {
        "Search file contents with a regular expression (Rust regex syntax: escape braces and parentheses, as in \"fn new\\(\"). \
         Ignores what .gitignore ignores. output_mode: \"files\" (default, the files that match, newest first), \"content\" \
         (matching lines with numbers; context adds lines around them) or \"count\". Filter files with glob (\"*.rs\"). \
         Use this instead of grep or rg in bash."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {
            "pattern": {"type": "string", "description": "Regular expression"},
            "path": {"type": "string", "description": "File or folder, default the working directory"},
            "glob": {"type": "string", "description": "Only files matching this, e.g. \"*.swift\" or \"src/**/*.{rs,toml}\""},
            "output_mode": {"type": "string", "enum": ["files", "content", "count"]},
            "ignore_case": {"type": "boolean"},
            "context": {"type": "integer", "description": "Lines before and after each match, content mode"},
            "multiline": {"type": "boolean", "description": "Let . match newlines and patterns span lines"},
            "limit": {"type": "integer", "description": "At most this many lines or files, default 250"}
        }, "required": ["pattern"]})
    }
    fn kind(&self, _args: &Value) -> Kind {
        Kind::Read
    }
    fn subject(&self, args: &Value) -> Option<String> {
        Some(args["path"].as_str().unwrap_or(".").to_string())
    }
    fn summary(&self, args: &Value) -> String {
        let p = args["pattern"].as_str().unwrap_or_default();
        match args["glob"].as_str() {
            Some(g) => format!("{p} in {g}"),
            None => p.to_string(),
        }
    }
    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput {
        let Some(pattern) = args["pattern"].as_str().filter(|p| !p.is_empty()) else { return ToolOutput::err("Give a pattern.") };
        let multiline = args["multiline"].as_bool().unwrap_or(false);
        let re = match RegexBuilder::new(pattern)
            .case_insensitive(args["ignore_case"].as_bool().unwrap_or(false))
            .multi_line(true)
            .dot_matches_new_line(multiline)
            .build()
        {
            Ok(r) => r,
            Err(e) => {
                let hint = if pattern.contains(['(', '{', '[']) { " Escape literal brackets with a backslash." } else { "" };
                return ToolOutput::err(format!("Not a valid regular expression: {e}{hint}"));
            }
        };
        let root = match root(self.0.as_ref(), args, ctx) {
            Ok(r) => r,
            Err(e) => return ToolOutput::err(e),
        };
        let patterns: Vec<String> = args["glob"].as_str().map(glob_patterns).unwrap_or_default();
        let refs: Vec<&str> = patterns.iter().map(String::as_str).collect();
        let place = self.0.as_ref();
        let files = if place.stat(&root).is_ok_and(|s| s.is_file) {
            vec![root.clone()]
        } else {
            match walk(place, &root, &refs) {
                Ok(f) => f,
                Err(e) => return ToolOutput::err(e),
            }
        };
        let files = place.narrow(files, pattern, args["ignore_case"].as_bool().unwrap_or(false));
        let mode = args["output_mode"].as_str().unwrap_or("files");
        let context = args["context"].as_u64().unwrap_or(0).min(20) as usize;
        let limit = args["limit"].as_u64().map(|l| l as usize).unwrap_or(GREP_DEFAULT_LIMIT).max(1);

        let mut out: Vec<String> = Vec::new();
        let mut bytes = 0;
        let mut cut = false;
        let mut matched_files = 0;
        let mut push = |line: String, out: &mut Vec<String>| -> bool {
            if out.len() >= limit || bytes + line.len() > GREP_BYTES {
                return false;
            }
            bytes += line.len() + 1;
            out.push(line);
            true
        };
        let mut contents: Vec<(&PathBuf, Option<Vec<u8>>)> = Vec::new();
        for some in files.chunks(place.together().max(1)) {
            match place.read_some(some, MAX_SEARCHED_FILE) {
                Ok(some_contents) => contents.extend(some.iter().zip(some_contents)),
                Err(e) => return ToolOutput::err(format!("Could not read files: {e}")),
            }
        }
        for (file, raw) in contents {
            if ctx.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return ToolOutput::err("Stopped by the user.");
            }
            let Some(raw) = raw else { continue };
            if raw.iter().take(8000).any(|&b| b == 0) {
                continue;
            }
            let text = String::from_utf8_lossy(&raw);
            if !re.is_match(&text) {
                continue;
            }
            matched_files += 1;
            let name = shown(file, ctx.cwd);
            match mode {
                "count" => {
                    if !cut && !push(format!("{name}:{}", re.find_iter(&text).count()), &mut out) {
                        cut = true;
                    }
                }
                "content" => {
                    if cut {
                        continue;
                    }
                    let lines: Vec<&str> = text.lines().collect();
                    // Line starts, to turn byte offsets of (possibly multi-line) matches into line numbers.
                    let mut starts = vec![0usize];
                    starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
                    let line_of = |offset: usize| starts.partition_point(|&s| s <= offset) - 1;
                    let mut hit = vec![false; lines.len()];
                    for m in re.find_iter(&text) {
                        let (a, b) = (line_of(m.start()), line_of(m.end().saturating_sub(1).max(m.start())));
                        for h in hit.iter_mut().take(b.min(lines.len().saturating_sub(1)) + 1).skip(a) {
                            *h = true;
                        }
                    }
                    let mut last: Option<usize> = None;
                    for i in 0..lines.len() {
                        let near = (i.saturating_sub(context)..=(i + context).min(lines.len() - 1)).any(|j| hit[j]);
                        if !near {
                            continue;
                        }
                        if context > 0 && last.is_some_and(|l| i > l + 1) && !push("--".into(), &mut out) {
                            cut = true;
                            break;
                        }
                        let sep = if hit[i] { ':' } else { '-' };
                        if !push(format!("{name}{sep}{}{sep}{}", i + 1, util::clip(lines[i], 500)), &mut out) {
                            cut = true;
                            break;
                        }
                        last = Some(i);
                    }
                }
                _ => {
                    if !cut && !push(name, &mut out) {
                        cut = true;
                    }
                }
            }
        }
        if out.is_empty() {
            return ToolOutput::ok(format!("No matches for {pattern}."));
        }
        if cut {
            out.push(format!("[Cut at {} lines; {matched_files}+ files match. Narrow with path or glob, or raise limit.]", out.len()));
        }
        ToolOutput::ok(out.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::place::Here;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn glob_and_grep_respect_gitignore() {
        let dir = std::env::temp_dir().join(format!("bla-search-{}", util::random_hex(8)));
        std::fs::create_dir_all(dir.join("src/deep")).unwrap();
        std::fs::create_dir_all(dir.join("target")).unwrap();
        let dir = dir.canonicalize().unwrap();
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(dir.join("src/a.rs"), "fn alpha() {}\nlet x = 1;\nfn beta() {}\n").unwrap();
        std::fs::write(dir.join("src/deep/b.rs"), "fn gamma() {}\n").unwrap();
        std::fs::write(dir.join("src/c.txt"), "fn not_rust\n").unwrap();
        std::fs::write(dir.join("target/x.rs"), "fn alpha() {}\n").unwrap();
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: &dir, root: &dir, cancel: &cancel, interactive: false };

        let g = Glob(Arc::new(Here)).run(&json!({"pattern": "*.rs"}), &ctx).content;
        assert!(g.contains("src/a.rs") && g.contains("src/deep/b.rs") && !g.contains("target"), "{g}");
        assert!(!Glob(Arc::new(Here)).run(&json!({"pattern": "src/*.rs"}), &ctx).content.contains("deep"));

        let files = Grep(Arc::new(Here)).run(&json!({"pattern": "fn alpha"}), &ctx).content;
        assert_eq!(files, "src/a.rs");
        let content = Grep(Arc::new(Here)).run(&json!({"pattern": "fn \\w+\\(", "glob": "*.rs", "output_mode": "content", "path": "src/a.rs"}), &ctx).content;
        assert_eq!(content, "src/a.rs:1:fn alpha() {}\nsrc/a.rs:3:fn beta() {}");
        let around = Grep(Arc::new(Here)).run(&json!({"pattern": "beta", "output_mode": "content", "context": 1}), &ctx).content;
        assert_eq!(around, "src/a.rs-2-let x = 1;\nsrc/a.rs:3:fn beta() {}");
        assert_eq!(Grep(Arc::new(Here)).run(&json!({"pattern": "fn", "glob": "*.rs", "output_mode": "count", "path": "src/a.rs"}), &ctx).content, "src/a.rs:2");
        assert!(Grep(Arc::new(Here)).run(&json!({"pattern": "fn alpha("}), &ctx).content.contains("Escape"));
        assert!(Grep(Arc::new(Here)).run(&json!({"pattern": "fn", "limit": 1, "glob": "*.rs", "output_mode": "content", "context": 0}), &ctx).content.contains("Cut at"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
