//! Commands that must not run twice (docs/adr/0017-node-sync.md): each is
//! noted by its id before the server acts on it, so a client whose link
//! broke can ask what became of it, and "refused" is certain.

use std::collections::{BTreeMap, HashMap};

use serde_json::{json, Value};

/// How many commands are remembered.
const KEPT: usize = 1024;

#[derive(Debug, Clone, PartialEq)]
enum State {
    Running,
    /// The reply it got: `{"result": …}` or `{"error": …}`.
    Done(Value),
    /// Asked about before it came: it will never run.
    Refused,
}

/// What to do with a command that has just come.
#[derive(Debug, PartialEq)]
pub enum Begin {
    /// New: act, then say [`Ops::finish`].
    Go,
    /// It ran before: the reply it got then.
    Again(Value),
    No(&'static str, &'static str),
}

/// The newest commands of this server process.
#[derive(Debug, Default)]
pub struct Ops {
    /// Commands so far; the newest one's number.
    count: u64,
    known: HashMap<String, (u64, State)>,
    order: BTreeMap<u64, String>,
    /// The number of the newest command that was forgotten.
    floor: u64,
}

impl Ops {
    pub fn count(&self) -> u64 {
        self.count
    }

    fn note(&mut self, id: &str, state: State) {
        self.count += 1;
        self.known.insert(id.to_string(), (self.count, state));
        self.order.insert(self.count, id.to_string());
        while self.known.len() > KEPT {
            let Some((number, oldest)) = self.order.pop_first() else {
                break;
            };
            self.known.remove(&oldest);
            self.floor = number;
        }
    }

    /// Command `id` came, made when its client had seen `ops` commands.
    pub fn begin(&mut self, id: &str, ops: u64) -> Begin {
        match self.known.get(id) {
            Some((_, State::Done(reply))) => Begin::Again(reply.clone()),
            Some((_, State::Running)) => Begin::No("op_running", "it is being done already"),
            Some((_, State::Refused)) => {
                Begin::No("op_refused", "it came after its client had given it up")
            }
            // It may have been given up, and that forgotten since.
            None if ops < self.floor => {
                Begin::No("op_too_old", "it was made too many commands ago")
            }
            None => {
                self.note(id, State::Running);
                Begin::Go
            }
        }
    }

    pub fn finish(&mut self, id: &str, reply: Value) {
        if let Some((_, state)) = self.known.get_mut(id) {
            *state = State::Done(reply);
        }
    }

    /// `deck.agent.op`: what became of command `id`. One that has not come is
    /// refused from now on, unless it may have come and been forgotten.
    pub fn look(&mut self, id: &str, ops: u64) -> Value {
        let mut reply = match self.known.get(id) {
            Some((_, State::Done(reply))) => {
                let mut v = reply.clone();
                v["state"] = json!("done");
                v
            }
            Some((_, State::Running)) => json!({ "state": "running" }),
            Some((_, State::Refused)) => json!({ "state": "refused" }),
            None if ops < self.floor => json!({ "state": "unknown" }),
            None => {
                self.note(id, State::Refused);
                json!({ "state": "refused" })
            }
        };
        reply["ops"] = json!(self.count);
        reply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_runs_once_and_its_reply_is_kept() {
        let mut ops = Ops::default();
        assert_eq!(ops.begin("a", 0), Begin::Go);
        assert_eq!(ops.look("a", 0), json!({ "state": "running", "ops": 1 }));
        assert!(matches!(ops.begin("a", 0), Begin::No("op_running", _)));
        let reply = json!({ "result": { "queued": false } });
        ops.finish("a", reply.clone());
        assert_eq!(
            ops.look("a", 0),
            json!({ "state": "done", "result": { "queued": false }, "ops": 1 })
        );
        assert_eq!(ops.begin("a", 1), Begin::Again(reply));
        assert_eq!(ops.count(), 1);
    }

    #[test]
    fn a_command_that_comes_after_it_was_given_up_never_runs() {
        let mut ops = Ops::default();
        assert_eq!(ops.look("late", 0)["state"], "refused");
        assert!(matches!(ops.begin("late", 0), Begin::No("op_refused", _)));
        assert_eq!(ops.look("late", 0)["state"], "refused");
    }

    #[test]
    fn what_may_have_been_forgotten_is_not_certain() {
        let mut ops = Ops::default();
        ops.begin("first", 0);
        ops.finish("first", json!({ "result": {} }));
        for i in 0..KEPT {
            assert_eq!(ops.begin(&format!("c{i}"), ops.count()), Begin::Go);
        }
        // `first` is gone from the table: whoever saw nothing after it
        // cannot be told that it did not happen.
        assert_eq!(ops.look("first", 0)["state"], "unknown");
        assert!(matches!(ops.begin("old", 0), Begin::No("op_too_old", _)));
        assert_eq!(ops.look("old", 0)["state"], "unknown");
        // One made after the newest forgotten one is.
        assert_eq!(ops.look("new", 1)["state"], "refused");
        assert_eq!((ops.known.len(), ops.order.len()), (KEPT, KEPT));
    }
}
