//! The box that puts a question to the user: pick one answer, pick several, or type your own.
//!
//! A question may have a deadline. When it passes, whoever asked is let go (`Answer::Later`) and the box stays: the
//! answer still counts whenever it comes, and reaches the model as a message. Any key pressed in the box starts the time
//! again, since someone is there. What the box does with a key is here; drawing it is the screen's.

use blablador_engine::turn::{Answer, Question};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// How the row for an answer in the user's own words starts.
const OWN: &str = "Something else: ";

pub struct Asked {
    pub text: String,
    options: Vec<String>,
    /// More than one option may be picked.
    several: bool,
    /// What was typed in the row for one's own words. None: this question has no such row (bla's own yes or no).
    own: Option<String>,
    picked: Vec<bool>,
    /// The highlighted row.
    pub at: usize,
    /// Whoever waits for the answer. None once it has gone on without one.
    waiting: Option<Sender<Answer>>,
    /// How long it waits, from the last key pressed here. None: as long as it takes.
    wait: Option<Duration>,
    until: Option<Instant>,
}

/// What a key did.
#[derive(Debug, PartialEq)]
pub enum Step {
    Stay,
    Done(Answer),
    /// Not the box's: the screen may use it (paging).
    Other,
}

impl Asked {
    /// bla's own question: one of these options, for as long as it takes.
    pub fn plain(text: &str, options: Vec<String>, waiting: Sender<Answer>) -> Asked {
        Asked { text: text.into(), picked: vec![false; options.len()], options, several: false, own: None, at: 0, waiting: Some(waiting), wait: None, until: None }
    }

    /// The model's question. `wait`: how long it holds the work up.
    pub fn new(q: &Question, wait: Option<Duration>, waiting: Sender<Answer>) -> Asked {
        let until = wait.map(|w| Instant::now() + w);
        Asked { several: q.several, own: Some(String::new()), wait, until, ..Asked::plain(&q.text, q.options.clone(), waiting) }
    }

    /// Nobody waits for it any more; it is there for whenever the user comes back.
    pub fn is_late(&self) -> bool {
        self.waiting.is_none()
    }

    /// Lets whoever asked go on once the time is up. True the moment that happens.
    pub fn give_up(&mut self) -> bool {
        let over = self.waiting.is_some() && self.until.is_some_and(|u| Instant::now() >= u);
        if over {
            self.waiting = None;
            self.until = None;
        }
        over
    }

    /// Hands the answer to whoever waits. Gives it back when nobody does.
    pub fn deliver(self, answer: Answer) -> Option<Answer> {
        match self.waiting {
            Some(to) => to.send(answer).err().map(|e| e.0),
            None => Some(answer),
        }
    }

    pub fn title(&self) -> String {
        if self.is_late() {
            return " Still open: bla went on without an answer ".into();
        }
        let what = if self.several { "Which? Space picks, Enter sends" } else { "Which?" };
        match self.until {
            Some(until) => {
                let left = until.saturating_duration_since(Instant::now()).as_secs();
                format!(" {what} · bla goes on in {}:{:02} ", left / 60, left % 60)
            }
            None => format!(" {what} "),
        }
    }

    /// The rows under the question, as text.
    pub fn rows(&self) -> Vec<String> {
        let mut rows: Vec<String> = self
            .options
            .iter()
            .enumerate()
            .map(|(i, o)| {
                let mark = match (self.several, self.picked[i]) {
                    (true, true) => "[x] ",
                    (true, false) => "[ ] ",
                    _ => "",
                };
                format!(" {}. {mark}{o} ", i + 1)
            })
            .collect();
        if let Some(own) = &self.own {
            let cursor = if self.on_own() { "▏" } else { "" };
            let start = if self.options.is_empty() { "" } else { OWN };
            rows.push(format!(" {start}{own}{cursor} "));
        }
        rows
    }

    fn on_own(&self) -> bool {
        self.own.is_some() && self.at == self.options.len()
    }

    fn last_row(&self) -> usize {
        (self.options.len() + usize::from(self.own.is_some())).saturating_sub(1)
    }

    pub fn paste(&mut self, text: &str) {
        if let Some(own) = &mut self.own {
            let pasted = text.split_whitespace().collect::<Vec<_>>().join(" ");
            if !pasted.is_empty() {
                if !own.is_empty() && !own.ends_with(' ') {
                    own.push(' ');
                }
                own.push_str(&pasted);
            }
            self.at = self.options.len();
            self.until = self.wait.map(|w| Instant::now() + w).filter(|_| self.waiting.is_some());
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> Step {
        if self.waiting.is_some() {
            self.until = self.wait.map(|w| Instant::now() + w);
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            // Declining is an answer too: the model is told to decide for itself rather than left waiting.
            KeyCode::Esc => Step::Done(Answer::Yours),
            KeyCode::Char('c') if ctrl => Step::Done(Answer::Yours),
            KeyCode::Up | KeyCode::BackTab => {
                self.at = self.at.saturating_sub(1);
                Step::Stay
            }
            KeyCode::Down | KeyCode::Tab => {
                self.at = (self.at + 1).min(self.last_row());
                Step::Stay
            }
            KeyCode::Enter => self.enter(),
            KeyCode::Backspace if self.on_own() => {
                self.own.as_mut().map(String::pop);
                Step::Stay
            }
            KeyCode::Char(c) if !ctrl && self.on_own() => {
                self.own.as_mut().unwrap().push(c);
                Step::Stay
            }
            KeyCode::Char(' ') if self.several && self.at < self.options.len() => {
                self.picked[self.at] = !self.picked[self.at];
                Step::Stay
            }
            // The number of an option, so a question with three answers takes 1, 2 or 3.
            KeyCode::Char(d) if d.is_ascii_digit() && d != '0' => {
                let i = d as usize - '1' as usize;
                if i < self.options.len() {
                    self.at = i;
                    if self.several {
                        self.picked[i] = !self.picked[i];
                        return Step::Stay;
                    }
                    return Step::Done(Answer::Said(self.options[i].clone()));
                }
                // Not the number of an option: it is the first character of an answer in one's own words.
                if let Some(own) = &mut self.own {
                    self.at = self.options.len();
                    own.push(d);
                }
                Step::Stay
            }
            // Typing words is answering in one's own.
            KeyCode::Char(c) if !ctrl && !c.is_whitespace() && self.own.is_some() => {
                self.at = self.options.len();
                self.own.as_mut().unwrap().push(c);
                Step::Stay
            }
            _ => Step::Other,
        }
    }

    fn enter(&self) -> Step {
        let own = self.own.as_deref().map(str::trim).filter(|o| !o.is_empty());
        let mut said: Vec<String> = Vec::new();
        if self.several {
            said = self.options.iter().zip(&self.picked).filter(|(_, p)| **p).map(|(o, _)| o.clone()).collect();
            // Enter on an option with nothing picked means that one.
            if said.is_empty() && own.is_none() && !self.on_own() {
                said.extend(self.options.get(self.at).cloned());
            }
            said.extend(own.map(str::to_string));
        } else if self.on_own() {
            said.extend(own.map(str::to_string));
        } else {
            said.extend(self.options.get(self.at).cloned());
        }
        if said.is_empty() {
            return Step::Stay;
        }
        Step::Done(Answer::Said(said.join("; ")))
    }
}

/// What a late answer reads like in the conversation.
pub fn late(question: &str, answer: &Answer) -> String {
    match answer {
        Answer::Said(said) => format!("My answer to your question \"{question}\": {said}"),
        _ => format!("I leave your question \"{question}\" to you."),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn press(a: &mut Asked, code: KeyCode) -> Step {
        a.key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn asked(options: &[&str], several: bool, wait: Option<Duration>) -> (Asked, std::sync::mpsc::Receiver<Answer>) {
        let (tx, rx) = channel();
        let q = Question { text: "Which one?".into(), options: options.iter().map(|o| o.to_string()).collect(), several, must_answer: false };
        (Asked::new(&q, wait, tx), rx)
    }

    #[test]
    fn one_is_picked_by_number_or_by_moving_there() {
        let (mut a, _rx) = asked(&["Rebase", "Merge"], false, None);
        assert_eq!(press(&mut a, KeyCode::Char('2')), Step::Done(Answer::Said("Merge".into())));
        let (mut a, _rx) = asked(&["Rebase", "Merge"], false, None);
        press(&mut a, KeyCode::Down);
        assert_eq!(press(&mut a, KeyCode::Enter), Step::Done(Answer::Said("Merge".into())));
        assert_eq!(press(&mut a, KeyCode::Esc), Step::Done(Answer::Yours));
    }

    #[test]
    fn several_are_picked_and_sent_together_with_ones_own_words() {
        let (mut a, _rx) = asked(&["Docs", "Tests", "Lint"], true, None);
        press(&mut a, KeyCode::Char('1'));
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Down);
        press(&mut a, KeyCode::Char(' '));
        assert_eq!(a.rows()[..3], [" 1. [x] Docs ", " 2. [ ] Tests ", " 3. [x] Lint "]);
        for c in "the changelog".chars() {
            press(&mut a, KeyCode::Char(c));
        }
        assert_eq!(press(&mut a, KeyCode::Enter), Step::Done(Answer::Said("Docs; Lint; the changelog".into())));
        let (mut none, _rx) = asked(&["Docs", "Tests"], true, None);
        assert_eq!(press(&mut none, KeyCode::Enter), Step::Done(Answer::Said("Docs".into())), "nothing picked: the one it is on");
    }

    #[test]
    fn words_are_an_answer_of_their_own_and_nothing_is_not() {
        let (mut a, _rx) = asked(&["Rebase", "Merge"], false, None);
        for c in "squash 2 of them".chars() {
            assert_eq!(press(&mut a, KeyCode::Char(c)), Step::Stay, "a digit among words is a digit");
        }
        press(&mut a, KeyCode::Backspace);
        assert_eq!(press(&mut a, KeyCode::Enter), Step::Done(Answer::Said("squash 2 of the".into())));
        let (mut empty, _rx) = asked(&[], false, None);
        assert_eq!(press(&mut empty, KeyCode::Enter), Step::Stay, "an empty line answers nothing");
        empty.paste("a pasted\nanswer");
        assert_eq!(press(&mut empty, KeyCode::Enter), Step::Done(Answer::Said("a pasted answer".into())));
        let (tx, _rx) = channel();
        let mut own = Asked::plain("Install?", vec!["Install".into(), "Cancel".into()], tx);
        assert_eq!(press(&mut own, KeyCode::Char('x')), Step::Other, "bla's own yes or no takes no words");
    }

    #[test]
    fn a_digit_that_is_not_an_option_is_words_and_paste_keeps_a_space() {
        let (mut a, _rx) = asked(&["Rebase", "Merge"], false, None);
        for c in "5 minutes".chars() {
            press(&mut a, KeyCode::Char(c));
        }
        assert_eq!(press(&mut a, KeyCode::Enter), Step::Done(Answer::Said("5 minutes".into())));
        let (mut b, _rx) = asked(&["a", "b"], false, None);
        for c in "foo".chars() {
            press(&mut b, KeyCode::Char(c));
        }
        b.paste(" bar\n");
        assert_eq!(press(&mut b, KeyCode::Enter), Step::Done(Answer::Said("foo bar".into())));
    }

    #[test]
    fn a_question_lets_go_after_its_time_and_still_takes_an_answer() {
        let (mut a, rx) = asked(&["Rebase", "Merge"], false, Some(Duration::from_secs(60)));
        assert!(!a.give_up(), "not yet");
        // The time is up; a key pressed here starts it again.
        a.until = Some(Instant::now() - Duration::from_millis(1));
        press(&mut a, KeyCode::Down);
        assert!(!a.give_up(), "someone is there: the time started again");
        a.until = Some(Instant::now() - Duration::from_millis(1));
        assert!(a.give_up() && a.is_late() && !a.give_up(), "once");
        let Step::Done(answer) = press(&mut a, KeyCode::Enter) else { panic!("it still takes an answer") };
        assert_eq!(late(&a.text, &answer), "My answer to your question \"Which one?\": Merge");
        assert_eq!(a.deliver(answer), Some(Answer::Said("Merge".into())), "nobody waits, so it comes back to be sent as a message");
        assert!(rx.try_recv().is_err());
    }
}
