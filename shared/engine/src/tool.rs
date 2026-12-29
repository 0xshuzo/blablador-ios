//! What a tool is: its schema, what kind of thing it does, and how it runs. A host supplies the tools.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// What a tool call does, for permission rules and plan mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Only looks: runs in parallel with other reads, allowed in plan mode.
    Read,
    /// Changes files.
    Write,
    /// Runs programs.
    Exec,
    /// Changes bla's own state (memory, a plan): allowed without asking.
    Internal,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolOutput {
    pub content: String,
    pub is_error: bool,
    /// Pictures for the model to see, as data URLs (reading an image file).
    pub images: Vec<String>,
    /// A picture for the screen only, drawn under the call (one the tool made, such as generate_image's): the
    /// model is not sent it.
    pub shown: Option<String>,
    /// A new working directory the tool left the session in (bash `cd`): the host moves later calls there.
    pub cwd: Option<PathBuf>,
    /// The tool stopped the call at its timeout (structured signal, not guessed from output text).
    pub timed_out: bool,
    /// The error content is already a complete structured message (JSON), not a plain string needing "Error: ".
    pub structured: bool,
}

impl ToolOutput {
    pub fn ok(content: impl Into<String>) -> ToolOutput {
        ToolOutput { content: content.into(), is_error: false, images: Vec::new(), shown: None, cwd: None, timed_out: false, structured: false }
    }

    pub fn err(content: impl Into<String>) -> ToolOutput {
        ToolOutput { content: content.into(), is_error: true, images: Vec::new(), shown: None, cwd: None, timed_out: false, structured: false }
    }
}

pub struct ToolCtx<'a> {
    /// Where relative paths resolve: the shell's current directory, changed by a successful bash `cd`.
    pub cwd: &'a Path,
    /// The project root: stays fixed for permissions, settings and identity even after a `cd`.
    pub root: &'a Path,
    pub cancel: &'a AtomicBool,
    /// Someone is at the keyboard: a chat, not a script, a helper or a one-shot run.
    pub interactive: bool,
}

pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    /// JSON Schema of the arguments.
    fn parameters(&self) -> Value;
    fn kind(&self, args: &Value) -> Kind;
    /// What permission rules match against: the command for bash, the path for file tools.
    fn subject(&self, _args: &Value) -> Option<String> {
        None
    }
    /// One line for the terminal.
    fn summary(&self, args: &Value) -> String {
        self.subject(args).unwrap_or_default()
    }
    /// A tool whose read-only or harmless nature is only a claim from outside (an MCP server's hint): it asks the
    /// first time in default mode unless an allow rule covers it, and "always" remembers it per tool.
    fn asks_first(&self) -> bool {
        false
    }
    /// This call always asks first, whatever the mode but yolo, and plan mode refuses it: for a call that installs
    /// gigabytes, which the user agrees to each time rather than once.
    fn always_asks(&self, _args: &Value) -> bool {
        false
    }
    /// Why a write with no path asks in default mode, in the tool's own words. None: the usual reason (memory and
    /// skills change what bla remembers in every session).
    fn ask_reason(&self, _args: &Value) -> Option<String> {
        None
    }
    fn run(&self, args: &Value, ctx: &ToolCtx) -> ToolOutput;
}

/// A plugin's verdict on a tool call. The strictest verdict of all plugins wins: Deny, then Ask, then Allow.
#[derive(Clone, Debug, PartialEq)]
pub enum Decision {
    Allow,
    Ask(String),
    Deny(String),
}

impl Decision {
    fn rank(&self) -> u8 {
        match self {
            Decision::Allow => 0,
            Decision::Ask(_) => 1,
            Decision::Deny(_) => 2,
        }
    }

    pub fn strictest(self, other: Decision) -> Decision {
        if other.rank() > self.rank() {
            other
        } else {
            self
        }
    }
}
