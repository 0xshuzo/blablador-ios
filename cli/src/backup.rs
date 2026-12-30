//! Which model takes over when the one at work cannot go on: one set of rules, whoever is asking.
//!
//! - [`models_for`] is the usual order of models.
//! - [`trouble`] is what an error says about a model, and [`worth_waiting`] whether a rate limit is short enough to sit out.
//! - [`Backups`] follows these rules for one conversation: a chat, a script, or a helper, each of which has one model at a
//!   time. A team's or an audit's many jobs follow them in [the engine](crate::engine), which decides who does what; an
//!   agent it starts has no backups of its own ([`crate::pace::ENV_RETRIES`]).

use crate::llm::Provider;
use blablador_models::audit as rules;
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// The models tried in order: the one asked for (deepseek at HZDR when none is), then the aliases that suit the job, so a
/// model that is down or out of quota hands the work on instead of stopping it. `name` and `mode` are a team member's;
/// a conversation has neither.
pub fn models_for(name: &str, mode: &str, asked: Option<&str>) -> Vec<String> {
    let by_role: &[&str] = if name == "verifier" || crate::plugins::swarm::group(name) == Some("verifier") {
        &["alias-large", "alias-huge", "alias-code", "alias-fast"]
    } else if mode == "plan" {
        &["alias-large", "alias-code", "alias-huge", "alias-fast"]
    } else {
        &["alias-code", "alias-large", "alias-huge", "alias-fast"]
    };
    let mut chain = vec![asked.unwrap_or(blablador_models::DEFAULT_MODEL).to_string()];
    if asked.is_some() {
        chain.push(blablador_models::DEFAULT_MODEL.to_string());
    }
    for m in by_role {
        if !chain.iter().any(|c| c == m) {
            chain.push(m.to_string());
        }
    }
    chain.dedup();
    chain
}

/// What an error says about the model that gave it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Trouble {
    /// Over its rate limit: it answers again after a while.
    Busy,
    /// The connection or a gateway, not the model as such.
    Network,
    /// The API key: every model would say the same.
    Key,
    /// The server did not take what was sent. Another model would not either, unless this one is gone.
    Request,
    /// The model: down, broken, not allowed, out of quota.
    Model,
}

pub fn trouble(error: &str) -> Trouble {
    let status = |codes: &[&str]| codes.iter().any(|c| error.starts_with(&format!("HTTP {c}")));
    if rules::is_rate_limit(error) {
        Trouble::Busy
    } else if rules::is_network_error(error) {
        Trouble::Network
    } else if status(&["401"]) {
        Trouble::Key
    } else if status(&["400", "413", "422"]) {
        Trouble::Request
    } else {
        Trouble::Model
    }
}

/// Whether a model that refuses for this long is waited for, when another could do the work.
pub fn worth_waiting(left: Duration) -> bool {
    left.as_secs() <= crate::pace::PATIENCE
}

/// How long a model that failed is left alone before it is asked again, and at least how long one over its limit is.
const REST: Duration = Duration::from_secs(10 * 60);
const REST_BUSY: Duration = Duration::from_secs(60);

/// One conversation's models: the one the user chose, and those that stand in for it.
#[derive(Default)]
pub struct Backups {
    /// In order. Empty: nobody stands in.
    list: Vec<String>,
    chosen: String,
    /// The one at work.
    at: String,
    resting: HashMap<String, Instant>,
}

impl Backups {
    pub fn new(list: Vec<String>) -> Backups {
        Backups { list, ..Default::default() }
    }

    /// The user chose this model, also when it was standing in for another.
    pub fn choose(&mut self, model: &str) {
        self.chosen = model.to_string();
        self.at = model.to_string();
        self.resting.remove(model);
    }

    /// A different conversation starts on its own model, with no resting or standing-in carried over.
    pub fn reset(&mut self, model: &str) {
        self.chosen = model.to_string();
        self.at = model.to_string();
        self.resting.clear();
    }

    pub fn chosen(&self) -> &str {
        &self.chosen
    }

    fn rests(&self, model: &str) -> bool {
        self.resting.get(model).is_some_and(|until| *until > Instant::now())
    }

    /// The model for a new message: the chosen one again once it has rested. `now` is the one the conversation is on.
    pub fn at_start(&mut self, now: &str) -> String {
        if self.at != now {
            self.choose(now);
        }
        if !self.rests(&self.chosen) || self.rests(&self.at) {
            self.at = self.chosen.clone();
        }
        self.at.clone()
    }

    /// The model at work gave up with this error: the one that takes over, or None when no other would do better.
    pub fn after(&mut self, error: &str, provider: &dyn Provider) -> Option<String> {
        // No network is not a model's fault: the same model answers once the computer is back.
        if blablador_engine::turn::offline(error) {
            return None;
        }
        let next = self.next(trouble(error), provider)?;
        let rest = match trouble(error) {
            Trouble::Busy => crate::pace::held_for(&self.at).unwrap_or_default().max(REST_BUSY),
            _ => REST,
        };
        self.resting.insert(std::mem::replace(&mut self.at, next.clone()), Instant::now() + rest);
        Some(next)
    }

    /// Whether another model could take over from the one at work, which is over its rate limit.
    pub fn elsewhere(&self, provider: &dyn Provider) -> bool {
        self.next(Trouble::Busy, provider).is_some()
    }

    fn next(&self, trouble: Trouble, provider: &dyn Provider) -> Option<String> {
        if self.list.is_empty() || trouble == Trouble::Key {
            return None;
        }
        // No list, no server: nothing another model could change.
        let served = provider.models().ok()?;
        if trouble == Trouble::Request && served.contains(&self.at) {
            return None;
        }
        let behind = |m: &str| provider.model_root(m).unwrap_or_else(|| m.to_string());
        let broken = behind(&self.at);
        std::iter::once(&self.chosen)
            .chain(&self.list)
            .filter(|m| **m != self.at && !self.rests(m) && served.contains(m))
            // A model already known to be refusing is not worth sending to now; another one is.
            .filter(|m| crate::pace::held_for(m).is_none())
            // Another name for the same model is as broken, but has a rate limit of its own.
            .find(|m| trouble == Trouble::Busy || behind(m) != broken)
            .cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::{Delta, Reply, Request};
    use std::sync::atomic::AtomicBool;

    /// Serves these models, given as (name, what is behind it). None: does not answer.
    struct Serves(Option<Vec<(String, String)>>);
    impl Provider for Serves {
        fn name(&self) -> &str {
            "fake"
        }
        fn stream(&self, _: &Request, _: &mut dyn FnMut(Delta), _: &AtomicBool) -> Result<Reply, String> {
            Err("not here".into())
        }
        fn models(&self) -> Result<Vec<String>, String> {
            self.0.as_ref().map(|l| l.iter().map(|(m, _)| m.clone()).collect()).ok_or("connection refused".into())
        }
        fn model_root(&self, model: &str) -> Option<String> {
            self.0.as_ref()?.iter().find(|(m, _)| m == model).map(|(_, r)| r.clone())
        }
    }

    /// Names only one test uses, since tests share one pace file.
    fn names(n: usize) -> Vec<String> {
        let tag = crate::util::random_hex(6);
        (0..n).map(|i| format!("m{i}-{tag}")).collect()
    }

    fn serves(models: &[String]) -> Serves {
        Serves(Some(models.iter().map(|m| (m.clone(), m.clone())).collect()))
    }

    fn on(models: &[String]) -> Backups {
        let mut b = Backups::new(models[1..].to_vec());
        assert_eq!(b.at_start(&models[0]), models[0]);
        b
    }

    #[test]
    fn an_error_says_whose_trouble_it_is() {
        for (error, whose) in [
            ("Rate limit reached for alias-fast. Try again in 30s.", Trouble::Busy),
            ("HTTP 503: busy", Trouble::Network),
            ("the connection broke: reset", Trouble::Network),
            ("HTTP 401: invalid key", Trouble::Key),
            ("HTTP 400: bad messages", Trouble::Request),
            ("HTTP 404: model not found", Trouble::Model),
            ("HTTP 500: internal error", Trouble::Model),
            ("quota exceeded", Trouble::Model),
        ] {
            assert_eq!(trouble(error), whose, "{error}");
        }
    }

    #[test]
    fn the_next_served_model_takes_over_and_the_chosen_one_comes_back_after_its_rest() {
        let m = names(4);
        // The first backup is not served.
        let server = serves(&[m[0].clone(), m[2].clone(), m[3].clone()]);
        let mut b = on(&m);
        assert_eq!(b.after("HTTP 500: broken", &server).as_ref(), Some(&m[2]));
        assert_eq!(b.at_start(&m[2]), m[2], "the chosen one still rests");
        assert_eq!(b.after("HTTP 500: broken", &server).as_ref(), Some(&m[3]));
        assert_eq!(b.after("HTTP 500: broken", &server), None, "all of them failed");
        b.resting.insert(m[0].clone(), Instant::now());
        assert_eq!(b.at_start(&m[3]), m[0], "rested");
    }

    #[test]
    fn what_the_user_chooses_stays() {
        let m = names(3);
        let mut b = on(&m);
        assert_eq!(b.after("HTTP 500: broken", &serves(&m)).as_ref(), Some(&m[1]));
        // The one standing in, chosen with /model: it is not left again for the first.
        b.choose(&m[1]);
        b.resting.clear();
        assert_eq!(b.at_start(&m[1]), m[1]);
        // A model set in any other way counts as chosen too.
        assert_eq!(b.at_start(&m[2]), m[2]);
        assert_eq!(b.chosen(), m[2]);
        // Another conversation starts fresh on its own model.
        b.reset(&m[0]);
        assert_eq!((b.chosen(), b.at.as_str()), (m[0].as_str(), m[0].as_str()));
    }

    #[test]
    fn no_other_model_is_tried_where_it_would_not_help() {
        let m = names(2);
        assert_eq!(on(&m).after("HTTP 401: invalid key", &serves(&m)), None);
        assert_eq!(on(&m).after("HTTP 400: bad messages", &serves(&m)), None);
        assert_eq!(on(&m).after("connection refused", &Serves(None)), None, "the server is gone, not the model");
        assert_eq!(on(&m[..1]).after("HTTP 500: broken", &serves(&m)), None, "no backups");
        assert_eq!(on(&m).after("io: failed to lookup address information: nodename nor servname", &serves(&m)), None, "no network");
        // The server does not have this model any more.
        assert_eq!(on(&m).after("HTTP 400: no such model", &serves(&m[1..])).as_ref(), Some(&m[1]));
    }

    #[test]
    fn another_name_for_the_same_model_helps_only_with_a_rate_limit() {
        let m = names(3);
        let server = Serves(Some(vec![(m[0].clone(), "same".into()), (m[1].clone(), "same".into()), (m[2].clone(), "other".into())]));
        assert_eq!(on(&m).after("HTTP 500: broken", &server).as_ref(), Some(&m[2]));
        assert_eq!(on(&m).after("Rate limit reached for it.", &server).as_ref(), Some(&m[1]));
        // One that is over its own limit for long is no help either.
        crate::pace::refused(&m[1], Some(600));
        assert_eq!(on(&m).after("Rate limit reached for it.", &server).as_ref(), Some(&m[2]));
    }

    #[test]
    fn the_usual_order_starts_with_the_one_asked_for() {
        let d = blablador_models::DEFAULT_MODEL;
        assert_eq!(models_for("verifier-2", "yolo", None), [d, "alias-large", "alias-huge", "alias-code", "alias-fast"]);
        assert_eq!(models_for("scout", "plan", None)[..2], [d, "alias-large"]);
        assert_eq!(models_for("parser", "accept-edits", Some("alias-huge")), ["alias-huge", d, "alias-code", "alias-large", "alias-fast"]);
    }
}
