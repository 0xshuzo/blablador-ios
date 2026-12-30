//! Task lists for multi-step work: `task_create`, `task_get`, `task_update` and `task_list`.
//!
//! Each task has an id, a subject and description, a status (`pending`, `in_progress`, `completed`), an optional
//! owner, free-form metadata, and dependencies (`blocks` / `blocked_by`, with cycle detection). State is rebuilt
//! from the conversation on resume or a branch switch, the ids start again from 1 once a round of tasks is all
//! completed and a new task is created, updates report only real changes (a repeated update is a no-op), and the
//! model is reminded when a task list has been left untouched for ten turns. `/tasks` shows the list.

use crate::llm::Message;
use crate::plugin::{CommandResult, CommandSpec, Ctx, Kind, Plugin, Session, Tool, ToolCtx, ToolOutput};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug, Default, PartialEq)]
struct Task {
    id: u32,
    subject: String,
    description: String,
    active_form: String,
    status: String,
    owner: String,
    metadata: Map<String, Value>,
    blocks: Vec<u32>,
    blocked_by: Vec<u32>,
}

#[derive(Default)]
struct State {
    tasks: Vec<Task>,
    hwm: u32,
    round: u32,
    session: Option<String>,
    replayed: bool,
    last_reminder_at: Option<usize>,
    nudged: bool,
}

/// Whether `from` reaches `to` through `blocks` edges in a candidate task graph.
fn reaches_in(tasks: &[Task], from: u32, to: u32) -> bool {
    let mut stack = vec![from];
    let mut seen = HashSet::new();
    while let Some(cur) = stack.pop() {
        if cur == to {
            return true;
        }
        if !seen.insert(cur) {
            continue;
        }
        if let Some(task) = tasks.iter().find(|t| t.id == cur) {
            stack.extend(task.blocks.iter().copied());
        }
    }
    false
}

impl State {
    fn working(&self) -> bool {
        self.tasks.iter().any(|t| t.status != "completed")
    }

    fn all_completed(&self) -> bool {
        !self.tasks.is_empty() && self.tasks.iter().all(|t| t.status == "completed")
    }

    fn reset_round(&mut self) {
        self.tasks.clear();
        self.hwm = 0;
        self.round += 1;
        self.nudged = false;
        self.last_reminder_at = None;
    }

    fn find(&self, id: u32) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    fn create(&mut self, args: &Value) -> Result<Task, String> {
        let subject = args["subject"].as_str().map(str::trim).filter(|s| !s.is_empty()).ok_or("Give the task a subject.")?.to_string();
        // A new task after every task of the previous round is done starts a fresh round with ids from 1.
        if self.all_completed() {
            self.reset_round();
        }
        self.hwm += 1;
        let task = Task {
            id: self.hwm,
            subject: subject.clone(),
            description: args["description"].as_str().unwrap_or_default().trim().to_string(),
            active_form: args["activeForm"].as_str().or_else(|| args["active_form"].as_str()).unwrap_or(&subject).trim().to_string(),
            status: "pending".into(),
            owner: args["owner"].as_str().unwrap_or_default().trim().to_string(),
            metadata: args["metadata"].as_object().cloned().unwrap_or_default(),
            blocks: Vec::new(),
            blocked_by: Vec::new(),
        };
        self.tasks.push(task.clone());
        Ok(task)
    }

    /// Applies an update; returns the task and whether anything changed. `deleted` removes the task.
    fn update(&mut self, id: u32, args: &Value) -> Result<(Task, bool), String> {
        if args["status"].as_str() == Some("deleted") {
            let Some(at) = self.tasks.iter().position(|t| t.id == id) else { return Err(format!("There is no task #{id}.")) };
            let task = self.tasks.remove(at);
            for other in self.tasks.iter_mut() {
                other.blocks.retain(|b| *b != id);
                other.blocked_by.retain(|b| *b != id);
            }
            return Ok((task, true));
        }
        let Some(current) = self.find(id).cloned() else { return Err(format!("There is no task #{id}.")) };
        let mut next = current.clone();
        let mut changed = false;
        if let Some(status) = args["status"].as_str() {
            if !["pending", "in_progress", "completed"].contains(&status) {
                return Err(format!("Unknown status {status}; use pending, in_progress, completed or deleted."));
            }
            if next.status != status {
                next.status = status.to_string();
                changed = true;
            }
        }
        for (arg, field) in [("subject", "subject"), ("description", "description"), ("activeForm", "active_form"), ("owner", "owner")] {
            let value = args[arg].as_str().or_else(|| if arg == "activeForm" { args["active_form"].as_str() } else { None });
            if let Some(v) = value {
                let v = v.trim().to_string();
                if field == "subject" && v.is_empty() {
                    return Err("A task subject cannot be blank.".into());
                }
                let slot = match field {
                    "subject" => &mut next.subject,
                    "description" => &mut next.description,
                    "active_form" => &mut next.active_form,
                    _ => &mut next.owner,
                };
                if *slot != v {
                    *slot = v;
                    changed = true;
                }
            }
        }
        if let Some(meta) = args["metadata"].as_object() {
            for (k, v) in meta {
                if v.is_null() {
                    if next.metadata.remove(k).is_some() {
                        changed = true;
                    }
                } else if next.metadata.get(k) != Some(v) {
                    next.metadata.insert(k.clone(), v.clone());
                    changed = true;
                }
            }
        }
        // Dependencies: validate the whole candidate graph (including every edge from this update) before
        // committing anything, so a rejected dependency leaves no partial mutation.
        let parse_ids = |key: &str| -> Result<Vec<u32>, String> {
            let mut out = Vec::new();
            let mut take = |v: &Value| -> Result<(), String> {
                match v {
                    Value::Number(n) => {
                        let raw = n.as_u64().ok_or_else(|| format!("Invalid task id {n}."))?;
                        out.push(u32::try_from(raw).map_err(|_| format!("Invalid task id {raw}: out of range."))?);
                    }
                    Value::String(s) => {
                        for word in s.split([',', ' ']) {
                            let word = word.trim().trim_start_matches('#');
                            if word.is_empty() {
                                continue;
                            }
                            out.push(word.parse::<u32>().map_err(|_| format!("Invalid task id {word:?}."))?);
                        }
                    }
                    Value::Null => {}
                    other => return Err(format!("Invalid task id {other}.")),
                }
                Ok(())
            };
            match &args[key] {
                Value::Array(a) => {
                    for v in a {
                        take(v)?;
                    }
                }
                Value::String(_) | Value::Number(_) => take(&args[key])?,
                Value::Null => {}
                other => return Err(format!("Invalid task ids for {key}: {other}.")),
            }
            Ok(out)
        };
        let add_blocks = parse_ids("addBlocks")?;
        let add_blocked_by = parse_ids("addBlockedBy")?;
        let mut candidate = self.tasks.clone();
        if let Some(slot) = candidate.iter_mut().find(|t| t.id == id) {
            *slot = next.clone();
        }
        for (list, blocks) in [(add_blocks, true), (add_blocked_by, false)] {
            for other in list {
                if other == id {
                    return Err("A task cannot depend on itself.".into());
                }
                if !candidate.iter().any(|t| t.id == other) {
                    return Err(format!("There is no task #{other}."));
                }
                // `blocks` means id -> other; `blockedBy` means other -> id.
                let (from, to) = if blocks { (id, other) } else { (other, id) };
                if reaches_in(&candidate, to, from) {
                    return Err(format!("That dependency would make a cycle: #{from} blocks #{to}, and #{to} already leads back to #{from}."));
                }
                if let Some(a) = candidate.iter_mut().find(|t| t.id == id) {
                    if blocks {
                        if !a.blocks.contains(&other) {
                            a.blocks.push(other);
                            changed = true;
                        }
                    } else if !a.blocked_by.contains(&other) {
                        a.blocked_by.push(other);
                        changed = true;
                    }
                }
                if let Some(b) = candidate.iter_mut().find(|t| t.id == other) {
                    if blocks {
                        if !b.blocked_by.contains(&id) {
                            b.blocked_by.push(id);
                        }
                    } else if !b.blocks.contains(&id) {
                        b.blocks.push(id);
                    }
                }
            }
        }
        self.tasks = candidate;
        Ok((self.find(id).cloned().expect("task exists"), changed))
    }


    fn render_list(&self) -> String {
        if self.tasks.is_empty() {
            return "No tasks.".into();
        }
        self.tasks
            .iter()
            .map(|t| {
                let mark = match t.status.as_str() {
                    "completed" => "☑",
                    "in_progress" => "◐",
                    _ => "☐",
                };
                let owner = if t.owner.is_empty() { String::new() } else { format!(" · owner {}", t.owner) };
                let open_blockers: Vec<String> =
                    t.blocked_by.iter().filter(|b| self.find(**b).is_some_and(|x| x.status != "completed")).map(|b| format!("#{b}")).collect();
                let blocked = if open_blockers.is_empty() { String::new() } else { format!(" · blocked by {}", open_blockers.join(", ")) };
                format!("{mark} #{}. {} [{}]{owner}{blocked}", t.id, t.subject, t.status)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn render_task(task: &Task, state: &State) -> String {
        let mut out = format!("#{} {} [{}]\n", task.id, task.subject, task.status);
        if !task.description.is_empty() {
            out.push_str(&format!("description: {}\n", task.description));
        }
        if !task.active_form.is_empty() {
            out.push_str(&format!("activeForm: {}\n", task.active_form));
        }
        if !task.owner.is_empty() {
            out.push_str(&format!("owner: {}\n", task.owner));
        }
        if !task.blocks.is_empty() {
            out.push_str(&format!("blocks: {}\n", task.blocks.iter().map(|b| format!("#{b}")).collect::<Vec<_>>().join(", ")));
        }
        if !task.metadata.is_empty() {
            let meta = serde_json::Value::Object(task.metadata.clone());
            out.push_str(&format!("metadata: {meta}\n"));
        }
        if !task.blocked_by.is_empty() {
            let open: Vec<String> = task.blocked_by.iter().filter(|b| state.find(**b).is_some_and(|x| x.status != "completed")).map(|b| format!("#{b}")).collect();
            out.push_str(&format!("blockedBy: {} (open: {})\n", task.blocked_by.iter().map(|b| format!("#{b}")).collect::<Vec<_>>().join(", "), if open.is_empty() { "none".into() } else { open.join(", ") }));
        }
        out.trim_end().to_string()
    }
}

fn id_arg(args: &Value) -> Option<u32> {
    args.get("taskId").or_else(|| args.get("task_id")).or_else(|| args.get("id")).and_then(|v| match v {
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        Value::String(s) => s.trim().trim_start_matches('#').parse::<u32>().ok(),
        _ => None,
    })
}

fn mentions_verification(tasks: &[Task]) -> bool {
    tasks.iter().any(|t| {
        let text = format!("{} {}", t.subject, t.description).to_lowercase();
        if ["验证", "测试", "检查"].iter().any(|w| text.contains(w)) {
            return true;
        }
        text.split(|c: char| !c.is_alphanumeric()).any(|word| {
            matches!(word, "verify" | "verification" | "verified" | "test" | "tests" | "testing" | "check" | "checks" | "checking")
        })
    })
}

fn tool_descriptions() -> (&'static str, &'static str, &'static str, &'static str) {
    (
        "Create a task in the task list for the current coding session. Use it for work with three or more distinct steps, \
         when the user gives a list of things to do, or to track a plan the user can follow. Do not use it for a single \
         straightforward task, a trivial task of fewer than three steps, or a purely conversational question. A task has \
         subject (short imperative title), description (what needs to be done), optional activeForm (present continuous \
         label) and optional owner/metadata. All tasks start pending; use task_update to mark one in_progress when you \
         start it and completed only when it is fully done and verified. Call task_list first to avoid duplicates.",
        "Get one task by its id: subject, description, status, owner, blocks and blockedBy. Use it to check full details and \
         dependencies before starting work; verify blockedBy is empty before beginning.",
        "Update a task by id. Status moves pending -> in_progress -> completed; use deleted to remove a task that is no \
         longer relevant. You can change subject, description, activeForm, owner, merge metadata (null deletes a key), or \
         add dependencies with addBlocks/addBlockedBy (a cycle is refused). Only mark completed when the work is fully \
         accomplished and verified; if blocked, keep it in_progress and add a task describing the blocker. Prefer task_get \
         before updating. An update that changes nothing returns a no-op message; do not re-mark a completed task.",
        "List all tasks with id, subject, status, owner and open blockers. Use it to see what is available, check progress, \
         or find the next task after completing one; prefer working in id order.",
    )
}

struct TaskCreateTool(Arc<Mutex<State>>);
impl Tool for TaskCreateTool {
    fn name(&self) -> &str {
        "task_create"
    }
    fn description(&self) -> &str {
        tool_descriptions().0
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {
            "subject": {"type": "string", "description": "A brief, actionable title in imperative form"},
            "description": {"type": "string", "description": "What needs to be done"},
            "activeForm": {"type": "string", "description": "Present continuous form shown while in_progress"},
            "owner": {"type": "string"},
            "metadata": {"type": "object"}
        }, "required": ["subject"]})
    }
    fn kind(&self, _: &Value) -> Kind {
        Kind::Internal
    }
    fn summary(&self, args: &Value) -> String {
        crate::util::clip(args["subject"].as_str().unwrap_or_default(), 60).to_string()
    }
    fn run(&self, args: &Value, _ctx: &ToolCtx) -> ToolOutput {
        let mut state = self.0.lock().unwrap();
        match state.create(args) {
            Ok(task) => ToolOutput::ok(format!("Created task #{}: {}\n\n{}", task.id, task.subject, state.render_list())),
            Err(e) => ToolOutput::err(e),
        }
    }
}

struct TaskGetTool(Arc<Mutex<State>>);
impl Tool for TaskGetTool {
    fn name(&self) -> &str {
        "task_get"
    }
    fn description(&self) -> &str {
        tool_descriptions().1
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"taskId": {"type": "string"}}, "required": ["taskId"]})
    }
    fn kind(&self, _: &Value) -> Kind {
        Kind::Internal
    }
    fn summary(&self, args: &Value) -> String {
        format!("#{}", id_arg(args).map(|i| i.to_string()).unwrap_or_default())
    }
    fn run(&self, args: &Value, _ctx: &ToolCtx) -> ToolOutput {
        let Some(id) = id_arg(args) else { return ToolOutput::err("Give taskId.") };
        let state = self.0.lock().unwrap();
        match state.find(id) {
            Some(task) => ToolOutput::ok(State::render_task(task, &state)),
            None => ToolOutput::err(format!("There is no task #{id}.")),
        }
    }
}

struct TaskUpdateTool(Arc<Mutex<State>>);
impl Tool for TaskUpdateTool {
    fn name(&self) -> &str {
        "task_update"
    }
    fn description(&self) -> &str {
        tool_descriptions().2
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {
            "taskId": {"type": "string"},
            "status": {"type": "string", "enum": ["pending", "in_progress", "completed", "deleted"]},
            "subject": {"type": "string"},
            "description": {"type": "string"},
            "activeForm": {"type": "string"},
            "owner": {"type": "string"},
            "metadata": {"type": "object"},
            "addBlocks": {"type": "array", "items": {"type": "string"}},
            "addBlockedBy": {"type": "array", "items": {"type": "string"}}
        }, "required": ["taskId"]})
    }
    fn kind(&self, _: &Value) -> Kind {
        Kind::Internal
    }
    fn summary(&self, args: &Value) -> String {
        format!("#{} → {}", id_arg(args).map(|i| i.to_string()).unwrap_or_default(), args["status"].as_str().unwrap_or("update"))
    }
    fn run(&self, args: &Value, _ctx: &ToolCtx) -> ToolOutput {
        let Some(id) = id_arg(args) else { return ToolOutput::err("Give taskId.") };
        let mut state = self.0.lock().unwrap();
        match state.update(id, args) {
            Ok((task, changed)) => {
                if args["status"].as_str() == Some("deleted") {
                    return ToolOutput::ok(format!("Deleted task #{id}: {}\n\n{}", task.subject, state.render_list()));
                }
                if !changed {
                    return ToolOutput::ok(format!("Task #{id} already {} — no fields changed (do not re-mark it).\n{}", task.status, State::render_task(&task, &state)));
                }
                let mut text = format!("Updated task #{id}.\n\n{}", State::render_task(&task, &state));
                // A round of several tasks completed without any verification step gets one nudge.
                if task.status == "completed" && state.all_completed() && state.tasks.len() >= 3 && !mentions_verification(&state.tasks) && !state.nudged {
                    state.nudged = true;
                    text.push_str("\n\nAll tasks are completed, but none of them is a verification step. Before reporting the work as finished, run the tests or the command that proves it works and read the result.");
                }
                ToolOutput::ok(text)
            }
            Err(e) => ToolOutput::err(e),
        }
    }
}

struct TaskListTool(Arc<Mutex<State>>);
impl Tool for TaskListTool {
    fn name(&self) -> &str {
        "task_list"
    }
    fn description(&self) -> &str {
        tool_descriptions().3
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {}})
    }
    fn kind(&self, _: &Value) -> Kind {
        Kind::Internal
    }
    fn summary(&self, _: &Value) -> String {
        "list tasks".into()
    }
    fn run(&self, _args: &Value, _ctx: &ToolCtx) -> ToolOutput {
        let state = self.0.lock().unwrap();
        ToolOutput::ok(state.render_list())
    }
}

pub struct Tasks {
    state: Arc<Mutex<State>>,
}

impl Tasks {
    pub fn new() -> Tasks {
        Tasks { state: Arc::default() }
    }

    /// Rebuilds tasks from the conversation's successful task tool calls. Always replays, because /tree moves the
    /// leaf within the same session; a call whose result is missing or was not a real success (cut off, step
    /// budget, cancelled, error) is skipped.
    fn sync_tasks(&self, messages: &[Message]) {
        let results: std::collections::HashMap<&str, &str> =
            messages.iter().filter(|m| m.role == "tool").filter_map(|m| m.tool_call_id.as_deref().map(|id| (id, m.content.as_str()))).collect();
        let compacted = messages.iter().any(|m| m.role == "user" && m.content.starts_with(blablador_engine::compaction::SUMMARY));
        let mut fresh = State::default();
        let mut saw_task_call = false;
        for m in messages.iter() {
            for c in &m.tool_calls {
                let tool = blablador_engine::calls::meant_tool(&c.name);
                if !matches!(tool.as_str(), "task_create" | "task_update") {
                    continue;
                }
                let Some(result) = results.get(c.id.as_str()) else { continue };
                let succeeded = if tool == "task_create" {
                    result.starts_with("Created task")
                } else {
                    result.starts_with("Updated task") || result.starts_with("Deleted task")
                };
                if !succeeded {
                    continue;
                }
                let Ok(args) = blablador_engine::calls::parse_arguments(&c.arguments) else { continue };
                saw_task_call = true;
                if tool == "task_create" {
                    let _ = fresh.create(&args);
                } else if let Some(id) = id_arg(&args) {
                    let _ = fresh.update(id, &args);
                    if result.contains("All tasks are completed, but none of them is a verification step") {
                        fresh.nudged = true;
                    }
                }
            }
        }
        let mut state = self.state.lock().unwrap();
        // Compaction can summarise away the task calls and their results: an empty replay over a compacted
        // history must not wipe the live task list.
        if saw_task_call || !(compacted && !state.tasks.is_empty()) {
            state.tasks = fresh.tasks;
            state.hwm = fresh.hwm;
            state.round = fresh.round;
            state.nudged = fresh.nudged;
        }
        state.replayed = true;
    }

    /// Rebuilds task state and reminds the model when a task list has been left untouched for ten assistant turns.
    fn update_from_history(&self, messages: &mut Vec<Message>) -> bool {
        self.sync_tasks(messages);
        let mut state = self.state.lock().unwrap();
        if state.tasks.is_empty() || !state.working() {
            return false;
        }
        let assistants = messages.iter().filter(|m| m.role == "assistant").count();
        let mut since_write = 0usize;
        for m in messages.iter().rev() {
            if m.role != "assistant" {
                continue;
            }
            if m.tool_calls.iter().any(|c| matches!(blablador_engine::calls::meant_tool(&c.name).as_str(), "task_create" | "task_update")) {
                break;
            }
            since_write += 1;
        }
        // Reconstruct when the last reminder was injected so a resumed session does not repeat it at once.
        let mut last_reminder = None;
        let mut seen_assistants = 0usize;
        for m in messages.iter() {
            if m.role == "assistant" {
                seen_assistants += 1;
            } else if m.note && m.content.contains("The task tools have not been used for") {
                last_reminder = Some(seen_assistants);
            }
        }
        state.last_reminder_at = last_reminder;
        let since_reminder = state.last_reminder_at.map(|at| assistants.saturating_sub(at)).unwrap_or(usize::MAX);
        if since_write >= 10 && since_reminder >= 10 {
            messages.push(Message::note(format!(
                "The task tools have not been used for {since_write} turns. If you are still working through the list, call \
                 task_update to mark the current task; if it is stale, update it. Current tasks:\n{}",
                state.render_list()
            )));
            state.last_reminder_at = Some(assistants);
            return true;
        }
        false
    }
}

impl Plugin for Tasks {
    fn name(&self) -> &str {
        "tasks"
    }
    fn description(&self) -> &str {
        "task_create, task_get, task_update and task_list: structured tasks with dependencies, reminders and /tasks"
    }
    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![
            Arc::new(TaskCreateTool(self.state.clone())),
            Arc::new(TaskGetTool(self.state.clone())),
            Arc::new(TaskUpdateTool(self.state.clone())),
            Arc::new(TaskListTool(self.state.clone())),
        ]
    }
    fn commands(&self) -> Vec<CommandSpec> {
        vec![CommandSpec { name: "tasks".into(), help: "show the task list".into() }]
    }
    fn session_start(&self, session: &Session) {
        let mut state = self.state.lock().unwrap();
        if state.session.as_deref() != Some(session.id) {
            state.session = Some(session.id.to_string());
            state.tasks.clear();
            state.hwm = 0;
            state.round = 0;
            state.replayed = false;
            state.last_reminder_at = None;
            state.nudged = false;
        }
    }
    fn before_request(&self, _ctx: &Ctx, messages: &mut Vec<Message>) -> bool {
        self.update_from_history(messages)
    }
    fn command(&self, _ctx: &Ctx, name: &str, _args: &str, messages: &mut Vec<Message>) -> Option<Result<CommandResult, String>> {
        if name != "tasks" {
            return None;
        }
        self.sync_tasks(messages);
        Some(Ok(CommandResult::Output(self.state.lock().unwrap().render_list())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    fn tools() -> (Tasks, Vec<Arc<dyn Tool>>) {
        let plugin = Tasks::new();
        let tools = plugin.tools();
        (plugin, tools)
    }

    fn ctx(cancel: &AtomicBool) -> ToolCtx<'_> {
        ToolCtx { cwd: std::path::Path::new("."), root: std::path::Path::new("."), cancel, interactive: false }
    }

    #[test]
    fn create_get_update_list_and_delete() {
        let (plugin, tools) = tools();
        let cancel = AtomicBool::new(false);
        let ctx = ctx(&cancel);
        let created = tools[0].run(&json!({"subject": "Read code", "description": "read src"}), &ctx);
        assert!(created.content.contains("Created task #1"), "{}", created.content);
        assert!(tools[0].run(&json!({"subject": "Fix it"}), &ctx).content.contains("Created task #2"));
        let list = tools[3].run(&json!({}), &ctx);
        assert!(list.content.contains("☐ #1. Read code [pending]") && list.content.contains("#2. Fix it"), "{}", list.content);
        let got = tools[1].run(&json!({"taskId": "1"}), &ctx);
        assert!(got.content.contains("description: read src"), "{}", got.content);
        let started = tools[2].run(&json!({"taskId": "1", "status": "in_progress", "owner": "me"}), &ctx);
        assert!(started.content.contains("[in_progress]") && started.content.contains("owner: me"), "{}", started.content);
        let noop = tools[2].run(&json!({"taskId": "1", "status": "in_progress", "owner": "me"}), &ctx);
        assert!(noop.content.contains("no fields changed"), "{}", noop.content);
        let deleted = tools[2].run(&json!({"taskId": "2", "status": "deleted"}), &ctx);
        assert!(deleted.content.contains("Deleted task #2"), "{}", deleted.content);
        assert!(!plugin.state.lock().unwrap().tasks.iter().any(|t| t.id == 2));
    }

    #[test]
    fn dependencies_are_symmetric_and_cycles_are_refused() {
        let (plugin, tools) = tools();
        let cancel = AtomicBool::new(false);
        let ctx = ctx(&cancel);
        tools[0].run(&json!({"subject": "A"}), &ctx);
        tools[0].run(&json!({"subject": "B"}), &ctx);
        tools[0].run(&json!({"subject": "C"}), &ctx);
        let ok = tools[2].run(&json!({"taskId": "1", "addBlocks": ["2"]}), &ctx);
        assert!(!ok.is_error, "{}", ok.content);
        let state = plugin.state.lock().unwrap();
        assert_eq!(state.find(1).unwrap().blocks, vec![2]);
        assert_eq!(state.find(2).unwrap().blocked_by, vec![1]);
        drop(state);
        let cycle = tools[2].run(&json!({"taskId": "2", "addBlocks": ["1"]}), &ctx);
        assert!(cycle.is_error && cycle.content.contains("cycle"), "{}", cycle.content);
        let list = tools[3].run(&json!({}), &ctx);
        assert!(list.content.contains("blocked by #1"), "{}", list.content);
    }

    #[test]
    fn same_update_cycles_and_partial_rejections_leave_state_untouched() {
        let (plugin, tools) = tools();
        let cancel = AtomicBool::new(false);
        let ctx = ctx(&cancel);
        tools[0].run(&json!({"subject": "A"}), &ctx);
        tools[0].run(&json!({"subject": "B"}), &ctx);
        tools[0].run(&json!({"subject": "C"}), &ctx);
        // A single update adding both directions is a cycle and must be refused atomically.
        let both = tools[2].run(&json!({"taskId": "1", "addBlocks": ["2"], "addBlockedBy": ["2"]}), &ctx);
        assert!(both.is_error, "{}", both.content);
        let state = plugin.state.lock().unwrap();
        assert!(state.find(1).unwrap().blocks.is_empty() && state.find(2).unwrap().blocked_by.is_empty(), "no partial mutation");
        drop(state);
        // A later invalid id rejects the whole list, leaving the earlier valid one unlinked.
        let partial = tools[2].run(&json!({"taskId": "1", "addBlocks": ["2", "99"]}), &ctx);
        assert!(partial.is_error, "{}", partial.content);
        let state = plugin.state.lock().unwrap();
        assert!(state.find(1).unwrap().blocks.is_empty());
        assert!(state.find(2).unwrap().blocked_by.is_empty());
        drop(state);
        // "#2" is the id the list prints, so it is accepted.
        let hash = tools[2].run(&json!({"taskId": "1", "addBlocks": ["#2"]}), &ctx);
        assert!(!hash.is_error, "{}", hash.content);
        assert_eq!(plugin.state.lock().unwrap().find(1).unwrap().blocks, vec![2]);
        let invalid = tools[2].run(&json!({"taskId": "1", "addBlocks": ["nope"]}), &ctx);
        assert!(invalid.is_error && invalid.content.contains("Invalid task id"), "{}", invalid.content);
    }

    #[test]
    fn verification_matches_words_not_substrings() {
        let tasks = vec![Task { subject: "Fix latest parser bug".into(), ..Default::default() }];
        assert!(!mentions_verification(&tasks));
        let tasks = vec![Task { subject: "Run tests".into(), ..Default::default() }];
        assert!(mentions_verification(&tasks));
    }

    #[test]
    fn replay_skips_calls_that_never_ran_and_rebuilds_on_branch_switches() {
        let plugin = Tasks::new();
        let create = crate::llm::ToolCall { id: "c1".into(), name: "task_create".into(), arguments: json!({"subject": "real"}).to_string() };
        let cut = crate::llm::ToolCall { id: "c2".into(), name: "task_create".into(), arguments: json!({"subject": "never"}).to_string() };
        let mut messages = vec![
            Message::user("go"),
            Message { role: "assistant".into(), tool_calls: vec![create.clone(), cut.clone()], ..Default::default() },
            Message::tool("c1", "Created task #1: real"),
            Message::tool("c2", "Not run: your reply was cut off at the model's output limit."),
        ];
        plugin.sync_tasks(&messages);
        assert_eq!(plugin.state.lock().unwrap().tasks.len(), 1, "the cut-off call was not replayed");
        // A branch switch to a shorter history with no task calls clears the list.
        let mut rewound = vec![Message::user("go")];
        plugin.sync_tasks(&mut rewound);
        assert!(plugin.state.lock().unwrap().tasks.is_empty());
    }

    #[test]
    fn a_completed_round_restarts_ids_and_nudges_verification_once() {
        let (plugin, tools) = tools();
        let cancel = AtomicBool::new(false);
        let ctx = ctx(&cancel);
        for subject in ["read", "edit", "write"] {
            tools[0].run(&json!({"subject": subject}), &ctx);
        }
        for id in 1..=3 {
            let out = tools[2].run(&json!({"taskId": id.to_string(), "status": "completed"}), &ctx);
            if id == 3 {
                assert!(out.content.contains("verification step"), "{}", out.content);
            }
        }
        // All done: a new task starts a fresh round with id 1.
        let fresh = tools[0].run(&json!({"subject": "Next round"}), &ctx);
        assert!(fresh.content.contains("Created task #1: Next round"), "{}", fresh.content);
        let state = plugin.state.lock().unwrap();
        assert_eq!(state.tasks.len(), 1);
        assert_eq!(state.round, 1);
    }

    #[test]
    fn state_is_replayed_from_history_and_reminded_after_ten_turns() {
        let plugin = Tasks::new();
        let tools = plugin.tools();
        let cancel = AtomicBool::new(false);
        let ctx = ctx(&cancel);
        tools[0].run(&json!({"subject": "fix parser"}), &ctx);
        let mut messages = vec![
            Message::user("go"),
            Message {
                role: "assistant".into(),
                tool_calls: vec![crate::llm::ToolCall {
                    id: "c1".into(),
                    name: "TaskCreate".into(),
                    arguments: json!({"subject": "fix parser"}).to_string(),
                }],
                ..Default::default()
            },
            Message::tool("c1", "Created task #1"),
        ];
        let resumed = Tasks::new();
        resumed.update_from_history(&mut messages);
        assert_eq!(resumed.state.lock().unwrap().tasks.len(), 1, "state replayed from a CamelCase tool name");
        for _ in 0..9 {
            messages.push(Message::assistant_text("working"));
        }
        assert!(!resumed.update_from_history(&mut messages), "not yet ten turns");
        messages.push(Message::assistant_text("still working"));
        assert!(resumed.update_from_history(&mut messages), "ten turns without an update");
        assert!(messages.last().unwrap().content.contains("have not been used"));
    }
}
