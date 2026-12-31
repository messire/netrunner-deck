//! What a server knows and no transcript says: who sent a message, which
//! process ran on which account, what that process said it spent, and which
//! conversations came from another node. Each server writes its own files;
//! every one reads them all.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use crate::bots::Bots;
use crate::figures::Usages;
use crate::record::{Record, Who, CLAUDE};

/// A message the server passed on to a conversation.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Origin {
    pub msg: String,
    pub sess: String,
    pub at: u64,
    #[serde(flatten)]
    pub who: Who,
    /// The conversation reviews somebody's work.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub review: bool,
}

/// A `claude` that was started: `<session>/<host epoch>/<start>`, or a run
/// without a session.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Proc {
    pub key: String,
    pub sess: Option<String>,
    pub at: u64,
    /// Whose model it ran; not told: Claude's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prov: Option<String>,
    #[serde(flatten)]
    pub who: Who,
    /// Its totals begin with these; `None`: not known.
    pub base: Option<Usages>,
    /// That is proven for this kind of start.
    pub settled: bool,
}

impl Proc {
    pub fn provider(&self) -> &str {
        self.prov.as_deref().unwrap_or(CLAUDE)
    }
}

/// What it said it had spent when a turn was over; it only grows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Total {
    pub key: String,
    /// The number of the event: a replay has the same.
    pub seq: u64,
    pub at: u64,
    pub usage: Usages,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
    /// It had subagents, whose calls its stream does not tell.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub sub: bool,
}

/// A conversation that came from another node.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Import {
    pub sess: String,
    /// The last row it came with, and that row's time over there.
    pub last: Option<String>,
    pub last_at: u64,
    pub at: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Line {
    Call(Box<Record>),
    Origin(Origin),
    Proc(Proc),
    Total(Total),
    Import(Import),
}

#[derive(Debug, Default)]
pub struct Facts {
    origins: HashMap<String, Origin>,
    /// By session, as they were sent.
    sent: HashMap<String, Vec<(u64, String)>>,
    /// What each conversation works on right now, as far as it said so.
    current: HashMap<String, String>,
    pub procs: BTreeMap<String, Proc>,
    started: HashMap<String, Vec<(u64, String)>>,
    pub totals: HashMap<String, Vec<Total>>,
    imports: HashMap<String, Import>,
    /// By day.
    pub calls: BTreeMap<String, Vec<Record>>,
    pub bots: Bots,
    pub bad: u64,
    /// The first message or process that was noted.
    began: Option<u64>,
}

fn put(list: &mut Vec<(u64, String)>, at: u64, id: &str) {
    if !list.iter().any(|(_, i)| i == id) {
        let to = list.partition_point(|(a, _)| *a <= at);
        list.insert(to, (at, id.to_string()));
    }
}

fn before(list: Option<&Vec<(u64, String)>>, at: u64) -> Option<&str> {
    let list = list?;
    let n = list.partition_point(|(a, _)| *a <= at);
    Some(&list.get(n.checked_sub(1)?)?.1)
}

impl Facts {
    /// Since when there are notes on this node.
    pub fn began(&self) -> Option<u64> {
        self.began
    }

    pub fn take(&mut self, line: Line) {
        if let Line::Origin(Origin { at, .. }) | Line::Proc(Proc { at, .. }) = &line {
            self.began = Some(self.began.map_or(*at, |b| b.min(*at)));
        }
        match line {
            Line::Call(r) => self.calls.entry(crate::day_of(r.at)).or_default().push(*r),
            Line::Origin(o) => {
                // (Of one whose conversation was not known yet only its id
                // tells what it began.)
                if !o.sess.is_empty() {
                    put(self.sent.entry(o.sess.clone()).or_default(), o.at, &o.msg);
                }
                match self.origins.get_mut(&o.msg) {
                    // (It is said again once its conversation is known.)
                    Some(old) if old.sess.is_empty() => old.sess = o.sess,
                    Some(_) => {}
                    None => drop(self.origins.insert(o.msg.clone(), o)),
                }
            }
            Line::Proc(p) => {
                if let (Some(sess), false) = (&p.sess, self.procs.contains_key(&p.key)) {
                    put(self.started.entry(sess.clone()).or_default(), p.at, &p.key);
                }
                self.procs.entry(p.key.clone()).or_insert(p);
            }
            Line::Total(t) => {
                let list = self.totals.entry(t.key.clone()).or_default();
                match list.iter_mut().find(|o| o.seq == t.seq) {
                    Some(old) if old.at <= t.at => {}
                    Some(old) => *old = t,
                    None => {
                        let to = list.partition_point(|o| o.seq < t.seq);
                        list.insert(to, t);
                    }
                }
            }
            Line::Import(i) => {
                let old = self.imports.entry(i.sess.clone()).or_default();
                if i.at >= old.at {
                    *old = i;
                }
            }
        }
    }

    pub fn origin(&self, msg: &str) -> Option<&Origin> {
        self.origins.get(msg)
    }

    /// The last message this conversation was sent until `at`.
    pub fn sent_before(&self, sess: &str, at: u64) -> Option<&Origin> {
        self.origins.get(before(self.sent.get(sess), at)?)
    }

    /// `sess` took this message in: from now on it works on that. What is
    /// returned has to be written down: which conversation it began was not
    /// known when it was passed on.
    pub fn taken(&mut self, sess: &str, msg: &str) -> Option<Origin> {
        let origin = self.origins.get(msg)?;
        self.current.insert(sess.to_string(), msg.to_string());
        origin.sess.is_empty().then(|| Origin {
            sess: sess.to_string(),
            ..origin.clone()
        })
    }

    /// What `sess` works on.
    pub fn works_on(&self, sess: &str) -> Option<&Origin> {
        let now = self.current.get(sess).and_then(|m| self.origins.get(m));
        now.or_else(|| self.sent_before(sess, u64::MAX))
    }

    /// The process of `sess` a call at `at` came from.
    pub fn proc_at(&self, sess: &str, at: u64) -> Option<&Proc> {
        self.procs.get(before(self.started.get(sess), at)?)
    }

    /// When the process after `proc` started on its conversation.
    pub fn next_start(&self, proc: &Proc) -> Option<u64> {
        let list = self.started.get(proc.sess.as_ref()?)?;
        list.iter().map(|(at, _)| *at).find(|at| *at > proc.at)
    }

    /// Since when `sess` is Deck's; `None`: nothing says it is.
    pub fn since(&self, sess: &str) -> Option<u64> {
        let first = |l: Option<&Vec<(u64, String)>>| l?.first().map(|(at, _)| *at);
        let (sent, started) = (first(self.sent.get(sess)), first(self.started.get(sess)));
        sent.into_iter().chain(started).min()
    }

    /// The tokens `sess` used after `from`, by what its processes said when a
    /// turn was over. `None`: none of them is known.
    pub fn spent(&self, sess: &str, from: u64) -> Option<u64> {
        let tokens = |u: &Usages| u.values().map(|f| f.tokens()).sum::<u64>();
        let of = |key: &String| {
            let all = self.totals.get(key).map_or(&[][..], |l| l);
            let Some(last) = all.last() else { return 0 };
            let had = all.iter().rfind(|t| t.at <= from).map(|t| &t.usage);
            let base = self.procs.get(key).and_then(|p| p.base.as_ref());
            let had = had.or(base).unwrap_or(&all[0].usage);
            tokens(&last.usage).saturating_sub(tokens(had))
        };
        let started = self.started.get(sess)?;
        Some(started.iter().map(|(_, key)| of(key)).sum())
    }

    pub fn import(&self, sess: &str) -> Option<&Import> {
        self.imports.get(sess)
    }

    pub fn has_process(&self, sess: &str) -> bool {
        self.started.contains_key(sess)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::figures::Figures;

    #[test]
    fn a_conversation_s_tokens_are_those_after_its_task_began() {
        let usage = |out: u64| {
            let f = Figures {
                out,
                ..Default::default()
            };
            Usages::from([("m".to_string(), f)])
        };
        let mut facts = Facts::default();
        for (key, at, base) in [("s/h/1", 10, 0), ("s/h/9", 100, 70)] {
            facts.take(Line::Proc(Proc {
                key: key.into(),
                sess: Some("s".into()),
                at,
                base: Some(usage(base)),
                ..Default::default()
            }));
        }
        for (key, seq, at, out) in [
            ("s/h/1", 2, 20, 30),
            ("s/h/1", 3, 40, 70),
            ("s/h/9", 10, 120, 75),
        ] {
            facts.take(Line::Total(Total {
                key: key.into(),
                seq,
                at,
                usage: usage(out),
                ..Default::default()
            }));
        }
        assert_eq!(facts.spent("s", 0), Some(75));
        // A chat that became a task after its first turn.
        assert_eq!(facts.spent("s", 25), Some(45));
        assert_eq!(facts.spent("other", 0), None);
    }
}
