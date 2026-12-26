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
}
