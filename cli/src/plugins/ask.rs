//! Asking the user a question with options, instead of burying one in a paragraph.
//!
//! bla's only structured prompt was the permission dialog. An agent that needed a decision wrote a wall of text
//! with the choices somewhere inside it and waited for the next message — which is how a question gets missed.
//!
//! It is a tool rather than part of the loop so `--no-plugin ask` turns it off, and so an agent's capability
//! profile can withhold it. A child must never have it: its stdin is closed and there is nobody to answer, so in
//! any run that cannot ask it declines at once and says what it wanted to know, rather than blocking a swarm for
//! twenty minutes on a question nobody will see.
//!
//! Someone who is there may still be away for an hour. So the question holds the work up only for a while
//! (`questionWait`), and then the model goes on with what does not depend on it, while the question stays open. The
//! model says when it must have the answer: then the part that needs it waits, however long that takes.

use crate::plugin::{Kind, Plugin, Tool, ToolCtx, ToolOutput};
use blablador_engine::turn::{Answer, Question};
use serde_json::{json, Value};
use std::sync::Arc;

/// At most this many options: past a handful a question is a menu, and a menu is a sign the question is wrong.
const MOST: usize = 4;

/// Reads the arguments, or says what is wrong with them.
fn read(args: &Value) -> Result<Question, String> {
    let text = args["question"].as_str().map(str::trim).filter(|t| !t.is_empty()).ok_or("Ask something.")?;
    let options: Vec<String> = args["options"]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    if options.len() == 1 {
        return Err("One option is no choice: give at least two, or none and let the user write the answer.".into());
    }
    if options.len() > MOST {
        return Err(format!("Give at most {MOST} options. More than that is a menu, not a question."));
    }
    let mut seen = options.clone();
    seen.sort();
    seen.dedup();
    if seen.len() != options.len() {
        return Err("Two options say the same thing.".into());
    }
    let flag = |name: &str| args[name].as_bool().unwrap_or(false);
    Ok(Question { text: text.to_string(), several: flag("several") && !options.is_empty(), options, must_answer: flag("must_answer") })
}

/// The question as it reads in the tool's result.
fn written(q: &Question) -> String {
    let options: Vec<String> = q.options.iter().enumerate().map(|(i, o)| format!("\n  {}. {o}", i + 1)).collect();
    format!("{}{}", q.text, options.concat())
}

struct AskTool;

impl Tool for AskTool {
    fn name(&self) -> &str {
        "ask_user"
    }
    fn description(&self) -> &str {
        "Ask the user a question, when you genuinely cannot choose: the answer changes what you do next, and guessing wrong \
         would waste the work. Give two to four options where you can; the user may also answer in their own words. Not for \
         choices with an obvious default, and not for asking permission — a tool that needs it asks for itself. When nobody \
         answers for a while you are told so: the question stays open and you go on with other work."
    }
    fn parameters(&self) -> Value {
        json!({"type": "object", "properties": {
            "question": {"type": "string", "description": "The whole question, standing on its own"},
            "options": {"type": "array", "items": {"type": "string"}, "description": "Two to four short, distinct answers. Leave out when only words can answer it"},
            "several": {"type": "boolean", "description": "The user may pick more than one"},
            "must_answer": {"type": "boolean", "description": "Set it when what comes next cannot be undone or only the user can know the answer: that part then waits for them"}
        }, "required": ["question"]})
    }
    /// Asking changes nothing, so no permission rule has to cover it.
    fn kind(&self, _: &Value) -> Kind {
        Kind::Internal
    }
    fn subject(&self, args: &Value) -> Option<String> {
        args["question"].as_str().map(String::from)
    }
    fn summary(&self, args: &Value) -> String {
        crate::util::clip(args["question"].as_str().unwrap_or_default(), 60).to_string()
    }
    /// Never reached in a chat: the loop recognises this tool and asks for it, because only the loop can reach
    /// the terminal. Running it directly means nothing was there to ask.
    fn run(&self, args: &Value, _: &ToolCtx) -> ToolOutput {
        match read(args) {
            Ok(question) => answer(&question, Answer::Nobody),
            Err(why) => ToolOutput::err(why),
        }
    }
}

/// Whether this tool call is a question for the user, and whether it is a sensible one. The agent loop asks
/// before running the tool, since the tool itself is given no way to reach the terminal.
pub fn wanted(tool: &str, args: &Value) -> Option<Result<Question, String>> {
    (tool == "ask_user").then(|| read(args))
}

/// Turns whatever the user said, or said nothing, into the tool's result.
pub fn answer(question: &Question, answer: Answer) -> ToolOutput {
    match answer {
        Answer::Said(said) => ToolOutput::ok(format!("The user answered: {said}")),
        Answer::Yours => ToolOutput::ok(format!("The user left this to you. The question was:\n{}\nPick the most reasonable answer, say which, and carry on.", written(question))),
        // Not an error: nothing went wrong, and a model told so would ask again.
        Answer::Later if question.must_answer => ToolOutput::ok(format!(
            "No answer yet: the user may be away. The question stays open on their screen, and the answer reaches you as a message:\n{}\n\
             Do nothing that depends on it until then, and do not ask again. Carry on with work that does not need it. When nothing \
             else is left, end your turn and say what you are waiting for.",
            written(question)
        )),
        Answer::Later => ToolOutput::ok(format!(
            "No answer yet: the user may be away. The question stays open on their screen, and an answer reaches you as a message:\n{}\n\
             Do not ask again. Carry on with work that does not depend on it. When only this is left, take the most reasonable \
             answer, one that is easy to change later, and say which you took.",
            written(question)
        )),
        // No one to answer: say what was wanted and get on, rather than hold the turn open on a question that
        // nobody will ever see.
        Answer::Nobody => ToolOutput::err(format!(
            "Nobody can answer here, so this is for you to decide. The question was:\n{}\nPick the most reasonable option, say \
             which you picked and why, and carry on.",
            written(question)
        )),
    }
}

pub struct Ask;

impl Plugin for Ask {
    fn name(&self) -> &str {
        "ask"
    }
    fn description(&self) -> &str {
        "ask_user: put a question to the user, to pick from or answer in words, without holding up the work for long"
    }
    fn tools(&self) -> Vec<Arc<dyn Tool>> {
        vec![Arc::new(AskTool)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sound(args: Value) -> Question {
        read(&args).unwrap()
    }

    #[test]
    fn a_question_needs_a_real_choice_or_none() {
        assert!(read(&json!({"question": "", "options": ["a", "b"]})).is_err());
        assert!(read(&json!({"question": "Which?", "options": ["only one"]})).is_err());
        let many: Vec<String> = (0..MOST + 1).map(|i| format!("option {i}")).collect();
        assert!(read(&json!({"question": "Which?", "options": many})).is_err(), "a menu is not a question");
        assert!(read(&json!({"question": "Which?", "options": ["same", "same"]})).is_err());
        let ok = sound(json!({"question": " Rebase or merge? ", "options": [" Rebase ", "Merge"]}));
        assert_eq!(ok, Question { text: "Rebase or merge?".into(), options: vec!["Rebase".into(), "Merge".into()], ..Default::default() });
        let open = sound(json!({"question": "What is the host called?", "several": true, "must_answer": true}));
        assert!(open.options.is_empty() && !open.several && open.must_answer, "nothing to pick several of");
    }

    /// The loop recognises the tool and asks for it, because a tool is handed a folder and a cancel flag and
    /// never the terminal. Anything else goes through its own `run`.
    #[test]
    fn only_a_question_is_taken_out_of_the_loop() {
        let args = json!({"question": "Rebase or merge?", "options": ["Rebase", "Merge"]});
        assert!(wanted("read", &args).is_none(), "an ordinary tool runs as itself");
        let question = wanted("ask_user", &args).expect("this one is asked for").expect("and it is a sound question");
        assert_eq!(question.options.len(), 2);
        // A badly formed question is refused here, before anything is put on the screen.
        assert!(wanted("ask_user", &json!({"question": "One?", "options": ["only"]})).unwrap().is_err());
    }

    /// Each way a question can end tells the model what to do next, with the question in front of it.
    #[test]
    fn every_ending_says_how_to_go_on() {
        let mut q = sound(json!({"question": "Rebase or merge?", "options": ["Rebase", "Merge"]}));
        let said = answer(&q, Answer::Said("Merge".into()));
        assert!(!said.is_error && said.content.ends_with("Merge"));
        let nobody = answer(&q, Answer::Nobody);
        assert!(nobody.is_error, "so the model does not read it as an answer");
        assert!(nobody.content.contains("for you to decide") && nobody.content.contains("Rebase or merge?\n  1. Rebase\n  2. Merge"));
        let later = answer(&q, Answer::Later).content;
        assert!(later.contains("stays open") && later.contains("take the most reasonable answer"), "{later}");
        q.must_answer = true;
        let later = answer(&q, Answer::Later).content;
        assert!(later.contains("Do nothing that depends on it") && !later.contains("most reasonable"), "a must is never guessed: {later}");
    }
}
