//! Reaching the bots of another node. Servers do not know each other; Deck
//! is signed in to all of them. An agent's request for another node waits
//! here until Deck fetches it, does it over there and brings the answer.
//! Without a Deck that is open the request ends with that reason.

use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::engine::Refusal;

/// Deck asks every few seconds: silent for longer, it is not there.
const DECK_GONE: Duration = Duration::from_secs(20);
const WAITING_MAX: usize = 50;

struct Job {
    id: u64,
    body: Value,
    taken_by: Option<String>,
    answer: Option<Result<Value, (String, String)>>,
}

#[derive(Default)]
struct Inner {
    jobs: Vec<Job>,
    last: u64,
    nodes: Value,
    seen: Option<Instant>,
}

#[derive(Default)]
pub struct Relay {
    inner: Mutex<Inner>,
    answered: Condvar,
}

/// A Deck may do these for an agent on another node. The user's own word
/// (`approve`) never comes from an agent.
const ALLOWED: &[&str] = &[
    "node",
    "list",
    "get",
    "history",
    "files",
    "diff",
    "check",
    "create",
    "update",
    "trial",
    "start",
    "pause",
    "stop",
    "retry",
    "resolve",
    "drop",
    "use",
    "delete",
    "event",
    "move",
    "ledger.search",
    "archive.list",
    "archive.restore",
    "hold.list",
    "ledger.bots",
    "ledger.context",
    "ledger.verify",
    "backup.list",
    "migration.get",
    "postmortem",
    "task.list",
    "task.set",
    "advise",
    "compare",
];

impl Relay {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Asks for `method` on `node`; blocks until the answer or `at_most`.
    pub fn ask(
        &self,
        node: &str,
        method: &str,
        params: Value,
        at_most: Duration,
    ) -> Result<Value, (String, String)> {
        let no = |code: &str, text: String| Err((code.to_string(), text));
        if !ALLOWED.contains(&method) {
            return no(
                "unknown_method",
                format!("{method} cannot be asked of another node"),
            );
        }
        if crate::compare::users_word(method, &params) {
            return no(
                "users_own",
                format!("{method}: that is the user's to say, on the bot's card in Deck"),
            );
        }
        let until = Instant::now() + at_most;
        let mut inner = self.lock();
        if inner.seen.is_none_or(|t| t.elapsed() > DECK_GONE) {
            return no("no_deck", "no Deck is connected to this server, and only Deck reaches the other nodes: ask the user to open it".into());
        }
        if inner.jobs.len() >= WAITING_MAX {
            return no(
                "busy",
                "too many requests for other nodes wait already".into(),
            );
        }
        inner.last += 1;
        let id = inner.last;
        let body = json!({ "id": id, "node": node, "method": method, "params": params });
        inner.jobs.push(Job {
            id,
            body,
            taken_by: None,
            answer: None,
        });
        loop {
            let left = until.saturating_duration_since(Instant::now());
            inner = self
                .answered
                .wait_timeout(inner, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            let at = inner.jobs.iter().position(|j| j.id == id);
            let Some(at) = at else {
                return no("internal_error", "the request got lost".into());
            };
            if inner.jobs[at].answer.is_some() || left.is_zero() {
                let job = inner.jobs.remove(at);
                return job.answer.unwrap_or_else(|| {
                    no("timeout", format!("no answer from {node} in time; it may still be done there: look before you ask again"))
                });
            }
        }
    }

    /// Deck is here; what waits for it.
    pub fn waiting(&self) -> Vec<Value> {
        let mut inner = self.lock();
        inner.seen = Some(Instant::now());
        inner
            .jobs
            .iter()
            .filter(|j| j.taken_by.is_none())
            .map(|j| j.body.clone())
            .collect()
    }

    /// One of several Decks takes the request; the others leave it alone.
    pub fn take(&self, id: u64, deck: &str) -> bool {
        let mut inner = self.lock();
        let job = inner
            .jobs
            .iter_mut()
            .find(|j| j.id == id && j.taken_by.is_none());
        job.map(|j| j.taken_by = Some(deck.into())).is_some()
    }

    pub fn answer(&self, id: u64, answer: Result<Value, (String, String)>) -> bool {
        let mut inner = self.lock();
        let job = inner.jobs.iter_mut().find(|j| j.id == id);
        let known = job.map(|j| j.answer = Some(answer)).is_some();
        self.answered.notify_all();
        known
    }

    /// What Deck last said about every node it knows.
    pub fn set_nodes(&self, nodes: Value) {
        let mut inner = self.lock();
        inner.nodes = nodes;
        inner.seen = Some(Instant::now());
    }

    /// The nodes, or nothing once no Deck is there to reach them.
    pub fn nodes(&self) -> Result<Value, Refusal> {
        let inner = self.lock();
        match inner.seen {
            Some(t) if t.elapsed() <= DECK_GONE && inner.nodes.is_array() => {
                Ok(inner.nodes.clone())
            }
            _ => Err((
                "no_deck",
                "no Deck is connected to this server: only this node is known".into(),
            )),
        }
    }

    /// Puts the bots that each other node has now into `nodes`: what Deck told
    /// may be most of a minute old. A node that does not answer keeps those,
    /// and `bots_old` says why.
    pub fn bots_now(&self, nodes: &mut Value, at_most: Duration) {
        let ask = |n: &mut Value| {
            let name = n["name"].as_str().unwrap_or("").to_string();
            match self.ask(&name, "node", json!({}), at_most) {
                Ok(now) => n["node"]["bots"] = now["bots"].clone(),
                Err((code, why)) => {
                    let why = if code == "timeout" {
                        "it did not answer in time"
                    } else {
                        &why
                    };
                    n["bots_old"] = json!(format!(
                        "{why}; its bots are compared as it told them before"
                    ));
                }
            }
        };
        std::thread::scope(|s| {
            for n in nodes.as_array_mut().into_iter().flatten() {
                if n["here"] != true && n["online"] == true && n["node"].is_object() {
                    s.spawn(|| ask(n));
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn one_deck_does_it_and_the_answer_comes_back() {
        let r = Arc::new(Relay::default());
        let ask = |r: &Relay, m: &str, ms| {
            r.ask(
                "vps",
                m,
                json!({ "id": "bot-1" }),
                Duration::from_millis(ms),
            )
        };
        assert_eq!(ask(&r, "list", 10).unwrap_err().0, "no_deck");
        r.waiting();
        assert_eq!(ask(&r, "approve", 10).unwrap_err().0, "unknown_method");
        assert_eq!(ask(&r, "list", 10).unwrap_err().0, "timeout");
        assert!(r.waiting().is_empty(), "an old request is not done later");
        let other = r.clone();
        let t = std::thread::spawn(move || ask(&other, "pause", 5000));
        let job = loop {
            if let Some(j) = r.waiting().pop() {
                break j;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let id = job["id"].as_u64().unwrap();
        assert!(r.take(id, "a") && !r.take(id, "b"));
        assert!(r.answer(id, Ok(json!("paused"))));
        assert_eq!(t.join().unwrap(), Ok(json!("paused")));
        assert!(!r.answer(id, Ok(json!("late"))));
    }

    #[test]
    fn the_bots_of_the_others_are_asked_for_now() {
        let r = Relay::default();
        let told =
            |name: &str| json!({ "name": name, "online": true, "node": { "bots": ["old"] } });
        let mut nodes = json!([told("Atlas"), told("Borea"), told("Cora"), told("Dune"), { "name": "Etna", "online": false }]);
        nodes[0]["here"] = json!(true);
        r.set_nodes(nodes.clone());
        std::thread::scope(|s| {
            s.spawn(|| {
                let mut left = 2;
                while left > 0 {
                    for job in r.waiting() {
                        let id = job["id"].as_u64().unwrap();
                        let answer = match job["node"].as_str().unwrap() {
                            "Borea" => json!({ "bots": ["new"] }),
                            // An older server knows nothing of `bots`.
                            "Cora" => json!({}),
                            _ => continue,
                        };
                        assert!(r.take(id, "a") && r.answer(id, Ok(answer)));
                        left -= 1;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
            });
            r.bots_now(&mut nodes, Duration::from_millis(500));
        });
        let bots = |i: usize| nodes[i]["node"]["bots"].clone();
        assert_eq!(bots(0), json!(["old"]), "its own server knows that better");
        assert_eq!((bots(1), bots(2)), (json!(["new"]), Value::Null));
        assert_eq!(bots(3), json!(["old"]));
        let old = nodes[3]["bots_old"].as_str().unwrap();
        assert!(old.contains("did not answer in time"), "{old}");
        assert!(nodes[1]["bots_old"].is_null() && nodes[4]["node"].is_null());
    }
}
