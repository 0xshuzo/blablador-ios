//! Plans and goals. `update_plan` keeps a visible checklist for multi-step work. `/goal <text>` sets a goal the
//! agent keeps working on until it calls `goal_status` with done or blocked: when it stops before that, the turn is
//! kept going with a nudge (the core allows a few continuations per turn), as in the Blablador apps. A `Stop` hook is
//! how a user makes a command decide "done", and the hook is told the open goal for that reason.

use crate::llm::Message;
use crate::plugin::{CommandResult, CommandSpec, Ctx, Kind, Plugin, Session, Tool, ToolCtx, ToolOutput};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct State {
    plan: Vec<(String, String)>,
    goal: Option<String>,
    /// done or blocked, with the summary.
    settled: Option<(String, String)>,
    /// The session this state belongs to, so a switch to another conversation starts clean.
    session: Option<String>,
    /// Whether the plan was rebuilt from the conversation's history (resume, /tree).
    replayed: bool,
    /// Assistant-turn count when the plan reminder was last injected.
    last_reminder_at: Option<usize>,
}

impl State {
    fn working(&self) -> bool {
        self.goal.is_some() && self.settled.is_none()
    }

    fn begin(&mut self, goal: &str) {
        self.goal = Some(goal.to_string());
        self.settled = None;
        self.plan.clear();
    }
}

/// The goal of this conversation, shared with the hooks: a `Stop` hook is told the open goal.
#[derive(Clone)]
pub struct Goals(Arc<Mutex<State>>);

impl Goals {
    /// The goal while it is open, or nothing.
    pub fn open(&self) -> Option<String> {
        let state = self.0.lock().unwrap();
        state.goal.clone().filter(|_| state.working())
    }

    /// Starts a goal, replacing any other.
    #[cfg(test)]
    pub fn start(&self, goal: &str) {
        self.0.lock().unwrap().begin(goal);
    }
}

/// The steps in an `update_plan` argument, or None when it has none.
fn parse_plan(args: &Value) -> Option<Vec<(String, String)>> {
    let items = args["plan"].as_array()?;
    let plan: Vec<(String, String)> =
        items.iter().filter_map(|i| Some((i["step"].as_str()?.trim().to_string(), i["status"].as_str().unwrap_or("pending").to_string()))).collect();
    (!plan.is_empty()).then_some(plan)
}

/// Whether a plan step names verification (so a finished plan that never mentions it gets one nudge).
fn mentions_verification(plan: &[(String, String)]) -> bool {
    plan.iter().any(|(step, _)| {
        let s = step.to_lowercase();
        ["verify", "verification", "test", "check", "验证", "测试", "检查"].iter().any(|w| s.contains(w))
    })
}

fn mark(status: &str) -> &'static str {
    match status {
        "done" | "completed" => "☑",
        "in_progress" => "◐",
        _ => "☐",
    }
}

fn checklist(plan: &[(String, String)]) -> String {
    plan.iter().map(|(step, status)| format!("{} {step}", mark(status))).collect::<Vec<_>>().join("\n")
}

struct UpdatePlan {
    state: Arc<Mutex<State>>,
}

impl Tool for UpdatePlan {
    fn name(&self) -> &str {
        "update_plan"
    }
    fn description(&self) -> &str {
        "Keep a short plan for work with three or more distinct steps: send the whole list each time, each step with \
         status pending, in_progress (exactly one at a time) or done. Mark a step done as soon as it is, and only once it \
         is checked; if what you learn changes the work, change the plan before going on. Skip it for simple tasks and \
         don't pad it with obvious steps. Don't repeat the plan in your reply."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {"plan": {"type": "array", "items": {"type": "object", "properties": {
            "step": {"type": "string"},
            "status": {"type": "string", "enum": ["pending", "in_progress", "done"]}
        }, "required": ["step", "status"]}}}, "required": ["plan"]})
    }
    fn kind(&self, _args: &Value) -> Kind {
        Kind::Internal
    }
    fn summary(&self, args: &Value) -> String {
        let items = args["plan"].as_array().map(|a| a.len()).unwrap_or(0);
        let done = args["plan"].as_array().into_iter().flatten().filter(|i| i["status"] == "done").count();
        format!("{done}/{items} done")
    }
    fn run(&self, args: &Value, _ctx: &ToolCtx) -> ToolOutput {
        if args["plan"].as_array().is_none() {
            return ToolOutput::err("Give plan: a list of {step, status}.");
        }
        let Some(plan) = parse_plan(args) else { return ToolOutput::err("The plan has no steps.") };
        let mut state = self.state.lock().unwrap();
        if plan == state.plan {
            return ToolOutput::ok(format!("The plan is unchanged (no fields changed).\n{}", checklist(&plan)));
        }
        let text = checklist(&plan);
        let all_done = plan.iter().all(|(_, s)| s == "done");
        state.plan = plan;
        // A plan of several steps marked all done without any verification step gets one reminder to check the
        // result before claiming it is finished.
        if all_done && state.plan.len() >= 3 && !mentions_verification(&state.plan) {
            return ToolOutput::ok(format!(
                "{text}\n\nAll steps are marked done, but none of them is a verification step. Before you report the work as \
                 finished, run the tests or the command that proves it works and read the result."
            ));
        }
        ToolOutput::ok(text)
    }
}

struct GoalStatus {
    state: Arc<Mutex<State>>,
}

impl Tool for GoalStatus {
    fn name(&self) -> &str {
        "goal_status"
    }
    fn description(&self) -> &str {
        "Only while a goal is set (/goal): report done when the goal is reached and verified, or blocked when you need the \
         user, with a short summary of what was done and what is left."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {
            "status": {"type": "string", "enum": ["done", "blocked"]},
            "summary": {"type": "string"}
        }, "required": ["status", "summary"]})
    }
    fn kind(&self, _args: &Value) -> Kind {
        Kind::Internal
    }
    fn summary(&self, args: &Value) -> String {
        args["status"].as_str().unwrap_or_default().to_string()
    }
    fn run(&self, args: &Value, _ctx: &ToolCtx) -> ToolOutput {
        let mut state = self.state.lock().unwrap();
        if state.goal.is_none() {
            return ToolOutput::err("No goal is set.");
        }
        let status = if args["status"] == "done" { "done" } else { "blocked" };
        state.settled = Some((status.into(), args["summary"].as_str().unwrap_or_default().to_string()));
        ToolOutput::ok(if status == "done" { "Goal reached. Tell the user briefly what was done." } else { "Noted. Tell the user what you need from them." })
    }
}

pub struct Plan {
    state: Arc<Mutex<State>>,
}

impl Plan {
    pub fn new() -> Plan {
        Plan { state: Arc::default() }
    }

    /// Rebuilds the plan from the conversation on resume or a branch switch, and reminds the model when a plan
    /// has been left untouched for ten assistant turns.
    fn update_from_history(&self, messages: &mut Vec<Message>, remind: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        // Always replay: /tree moves the leaf within the same session, so the plan from the abandoned branch must
        // not survive. Only calls whose tool result is not an error count.
        let results: std::collections::HashMap<&str, &str> =
            messages.iter().filter(|m| m.role == "tool").filter_map(|m| m.tool_call_id.as_deref().map(|id| (id, m.content.as_str()))).collect();
        let mut found: Option<Vec<(String, String)>> = None;
        for m in messages.iter() {
            for c in &m.tool_calls {
                if blablador_engine::calls::meant_tool(&c.name) != "update_plan" {
                    continue;
                }
                if results.get(c.id.as_str()).is_some_and(|r| r.starts_with("Error")) {
                    continue;
                }
                if let Ok(args) = blablador_engine::calls::parse_arguments(&c.arguments) {
                    if let Some(plan) = parse_plan(&args) {
                        found = Some(plan);
                    }
                }
            }
        }
        state.plan = found.unwrap_or_default();
        state.replayed = true;
        if !remind {
            return false;
        }
        if state.plan.is_empty() || state.plan.iter().all(|(_, s)| s == "done") {
            return false;
        }
        let assistants = messages.iter().filter(|m| m.role == "assistant").count();
        let mut since_write = 0usize;
        for m in messages.iter().rev() {
            if m.role != "assistant" {
                continue;
            }
            if m.tool_calls.iter().any(|c| blablador_engine::calls::meant_tool(&c.name) == "update_plan") {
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
            } else if m.note && m.content.contains("The plan has not been updated for") {
                last_reminder = Some(seen_assistants);
            }
        }
        state.last_reminder_at = last_reminder;
        let since_reminder = state.last_reminder_at.map(|at| assistants.saturating_sub(at)).unwrap_or(usize::MAX);
        if since_write >= 10 && since_reminder >= 10 {
            messages.push(Message::reminder(format!(
                "The plan has not been updated for {since_write} turns. If you are still working through it, call \
                 update_plan to mark the current step; if it is stale, update it. Current plan:\n{}",
                checklist(&state.plan)
            )));
            state.last_reminder_at = Some(assistants);
            return true;
        }
        false
    }

    /// The handle other plugins use to read or start this conversation's goal.
    pub fn goals(&self) -> Goals {
        Goals(self.state.clone())
    }
}

impl Plugin for Plan {
    fn name(&self) -> &str {
        "plan"
    }
    fn description(&self) -> &str {
        "update_plan checklists and /goal: keep working until a goal is reached"
    }
    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(UpdatePlan { state: self.state.clone() }), Arc::new(GoalStatus { state: self.state.clone() })]
    }
    fn commands(&self) -> Vec<CommandSpec> {
        vec![
            CommandSpec { name: "goal".into(), help: "TEXT: work until it is reached; /goal shows it, /goal clear ends it".into() },
            CommandSpec { name: "plan".into(), help: "show the current plan".into() },
        ]
    }
    fn system_prompt(&self, _session: &Session, sections: &mut Vec<String>) {
        sections.push(
            "For work with several steps, keep a plan with update_plan and mark steps done as you finish them. When a goal is set \
             (the user's message starts with GOAL:), keep working through it without asking for confirmation until it is \
             reached and verified (run the tests or check the result), then call goal_status done; call goal_status blocked only \
             when you truly need the user."
                .into(),
        );
    }
    fn session_start(&self, session: &Session) {
        let mut state = self.state.lock().unwrap();
        if state.session.as_deref() != Some(session.id) {
            state.session = Some(session.id.to_string());
            state.plan.clear();
            state.goal = None;
            state.settled = None;
            state.replayed = false;
            state.last_reminder_at = None;
        }
    }

    fn before_request(&self, _ctx: &Ctx, messages: &mut Vec<Message>) -> bool {
        self.update_from_history(messages, true)
    }

    fn command(&self, _ctx: &Ctx, name: &str, args: &str, messages: &mut Vec<Message>) -> Option<Result<CommandResult, String>> {
        let mut state = self.state.lock().unwrap();
        match name {
            "plan" => {
                drop(state);
                self.update_from_history(messages, false);
                let state = self.state.lock().unwrap();
                Some(Ok(CommandResult::Output(if state.plan.is_empty() { "No plan yet.".into() } else { checklist(&state.plan) })))
            }
            "goal" if args.is_empty() => Some(Ok(CommandResult::Output(match (&state.goal, &state.settled) {
                (None, _) => "No goal. /goal TEXT sets one.".into(),
                (Some(g), None) => format!("Goal (working): {g}"),
                (Some(g), Some((s, summary))) => format!("Goal ({s}): {g}\n{summary}"),
            }))),
            "goal" if args == "clear" || args == "end" => {
                state.goal = None;
                state.settled = None;
                Some(Ok(CommandResult::Output("Goal cleared.".into())))
            }
            "goal" => {
                state.begin(args);
                Some(Ok(CommandResult::Prompt(format!(
                    "GOAL: {args}\n\nWork towards this goal on your own: plan it with update_plan, do the work, verify it, and call goal_status when it is done or you are blocked."
                ))))
            }
            _ => None,
        }
    }
    fn turn_end(&self, _session: &Session, _messages: &[Message]) -> Option<String> {
        let state = self.state.lock().unwrap();
        if !state.working() {
            return None;
        }
        state.goal.as_ref().map(|goal| format!(
            "The goal is not settled yet: {goal}\nKeep going with the next step. If it is reached and verified, call goal_status done; if you need the user, call goal_status blocked."
        ))
    }
    fn goal_open(&self, _session: &Session) -> bool {
        self.state.lock().unwrap().working()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;

    #[test]
    fn plan_and_goal() {
        let plugin = Plan::new();
        let tools = plugin.tools();
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: std::path::Path::new("."), root: std::path::Path::new("."), cancel: &cancel, interactive: false };
        let out = tools[0].run(&json!({"plan": [{"step": "read", "status": "done"}, {"step": "fix", "status": "in_progress"}]}), &ctx);
        assert_eq!(out.content, "☑ read\n◐ fix");
        let session = Session { id: "s", cwd: std::path::Path::new("."), shell_cwd: std::path::Path::new("."), interactive: true, measured: None, measured_at: 0, window: None };
        assert!(plugin.turn_end(&session, &[]).is_none());
        plugin.state.lock().unwrap().goal = Some("tests pass".into());
        assert!(plugin.turn_end(&session, &[]).unwrap().contains("tests pass"));
        assert!(!tools[1].run(&json!({"status": "done", "summary": "ok"}), &ctx).is_error);
        assert!(plugin.turn_end(&session, &[]).is_none());
    }

    #[test]
    fn a_plan_survives_a_resume_and_repeats_are_noops() {
        let plugin = Plan::new();
        let tools = plugin.tools();
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: std::path::Path::new("."), root: std::path::Path::new("."), cancel: &cancel, interactive: false };
        let session = Session { id: "s1", cwd: std::path::Path::new("."), shell_cwd: std::path::Path::new("."), interactive: true, measured: None, measured_at: 0, window: None };
        plugin.session_start(&session);
        let plan = json!({"plan": [{"step": "read", "status": "done"}, {"step": "fix", "status": "in_progress"}]});
        let first = tools[0].run(&plan, &ctx);
        assert_eq!(first.content, "☑ read\n◐ fix");
        let again = tools[0].run(&plan, &ctx);
        assert!(again.content.contains("unchanged"), "{}", again.content);
        // A fresh process (new plugin) rebuilds the plan from the conversation's update_plan call.
        let resumed = Plan::new();
        let mut messages = vec![
            Message::user("do it"),
            Message {
                role: "assistant".into(),
                tool_calls: vec![crate::llm::ToolCall { id: "c1".into(), name: "update_plan".into(), arguments: plan.to_string() }],
                ..Default::default()
            },
        ];
        resumed.update_from_history(&mut messages, true);
        assert_eq!(resumed.state.lock().unwrap().plan.len(), 2);
    }

    #[test]
    fn a_finished_plan_without_verification_gets_one_nudge() {
        let plugin = Plan::new();
        let tools = plugin.tools();
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: std::path::Path::new("."), root: std::path::Path::new("."), cancel: &cancel, interactive: false };
        let out = tools[0].run(&json!({"plan": [{"step": "read", "status": "done"}, {"step": "edit", "status": "done"}, {"step": "write", "status": "done"}]}), &ctx);
        assert!(out.content.contains("verification step"), "{}", out.content);
        let checked = tools[0].run(&json!({"plan": [{"step": "read", "status": "done"}, {"step": "edit", "status": "done"}, {"step": "run tests", "status": "done"}]}), &ctx);
        assert!(!checked.content.contains("verification step"));
    }

    #[test]
    fn an_untouched_plan_is_reminded_after_ten_turns() {
        let plugin = Plan::new();
        let tools = plugin.tools();
        let cancel = AtomicBool::new(false);
        let ctx = ToolCtx { cwd: std::path::Path::new("."), root: std::path::Path::new("."), cancel: &cancel, interactive: false };
        let session = Session { id: "s1", cwd: std::path::Path::new("."), shell_cwd: std::path::Path::new("."), interactive: true, measured: None, measured_at: 0, window: None };
        plugin.session_start(&session);
        tools[0].run(&json!({"plan": [{"step": "fix", "status": "in_progress"}]}), &ctx);
        let mut messages = vec![
            Message::user("go"),
            Message { role: "assistant".into(), tool_calls: vec![crate::llm::ToolCall { id: "c1".into(), name: "update_plan".into(), arguments: json!({"plan":[{"step":"fix","status":"in_progress"}]}).to_string() }], ..Default::default() },
        ];
        for _ in 0..9 {
            messages.push(Message::assistant_text("working"));
        }
        assert!(!plugin.update_from_history(&mut messages, true), "not yet ten turns");
        messages.push(Message::assistant_text("still working"));
        assert!(plugin.update_from_history(&mut messages, true), "ten turns without an update");
        assert!(messages.last().unwrap().content.contains("has not been updated"));
    }
}
