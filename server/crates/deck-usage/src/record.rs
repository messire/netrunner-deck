//! One line of the store. What is not known is left out, never 0.

use serde::{Deserialize, Serialize};

use crate::figures::{Figures, Usages};

pub const FORMAT: u32 = 1;

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Call,
    /// A call that came with a moved conversation.
    Foreign,
    /// A compaction: no line says what it cost.
    Compact,
    /// A request without an answer.
    Request,
    /// A line that could not be read.
    Bad,
    /// What an old conversation says it spent in all.
    Cost,
}

/// Whose it is: from what the server did, never from a text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Who {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub acct: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cons: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub src: Option<String>,
    /// The run of a bot it was made in, or that began its chain
    /// ([`crate::bots::by`]).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

/// Guesses noted in `inc`.
pub const GUESS_ACCOUNT: &str = "identity";
/// Written before its file was made, and nothing says who brought it.
pub const COPIED: &str = "copied";
/// Its time is on the rest of its run.
pub const TIME_ON_REST: &str = "ms@rest";

/// The provider of a run that names none, and of every transcript.
pub const CLAUDE: &str = "claude";

/// Deck starts Claude on a subscription only; of others nobody said.
pub fn plan_of(provider: &str) -> Option<String> {
    (provider == CLAUDE).then(|| "subscription".into())
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub v: u32,
    pub k: Kind,
    pub id: String,
    /// The request, or the first line where that is not known.
    pub at: u64,
    /// The last line.
    pub end: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub prov: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sess: Option<String>,
    /// The process it belongs to, where there is no session.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    /// The message that opened its turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub msg: Option<String>,
    #[serde(flatten)]
    pub who: Who,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<u64>,
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    pub input: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cr: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cw: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cw1h: Option<u64>,
    /// Millionths of a USD, only if the provider says so.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub paid: Option<u64>,
    /// The price in percent of the list's, where it is not 100.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub inc: Vec<String>,
    /// Of `Cost`: the totals, and when the conversation began.
    #[serde(skip_serializing_if = "Usages::is_empty")]
    pub usage: Usages,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<u64>,
}

impl Record {
    pub fn new(k: Kind, id: String, at: u64) -> Record {
        Record {
            v: FORMAT,
            k,
            id,
            at,
            end: at,
            ..Default::default()
        }
    }

    /// What is known of it, the rest as 0.
    pub fn figures(&self) -> Figures {
        Figures {
            input: self.input.unwrap_or(0),
            out: self.out.unwrap_or(0),
            cr: self.cr.unwrap_or(0),
            cw: self.cw.unwrap_or(0),
            cw1h: self.cw1h.unwrap_or(0),
        }
    }

    /// Billionths of a USD; `None`: no price, or a figure is missing. `one`:
    /// it is a single call.
    pub fn estimate(&self, one: bool) -> Option<u64> {
        self.input.and(self.out).and(self.cr).and(self.cw)?;
        crate::price::estimate(&self.model, &self.figures(), self.price.unwrap_or(100), one)
    }

    /// What is missing or guessed, by the names of the wire.
    pub fn incomplete(&self) -> Vec<String> {
        let missing = [
            ("in", self.input.is_none()),
            ("out", self.out.is_none()),
            ("cr", self.cr.is_none()),
            ("cw", self.cw.is_none()),
            (
                "ms",
                self.ms.is_none() && !self.inc.iter().any(|i| i == TIME_ON_REST),
            ),
            (GUESS_ACCOUNT, self.who.acct.is_none()),
            ("stage", self.who.stage.is_none()),
            ("source", self.who.src.is_none()),
        ];
        let mut all: Vec<String> = self.inc.clone();
        for (name, is) in missing {
            if is && !all.iter().any(|a| a == name) {
                all.push(name.into());
            }
        }
        all
    }

    /// The same call, met again: whatever comes first, the outcome is one.
    pub fn merge(self, other: Record) -> Record {
        // What is a call here is no foreign one.
        if self.k != other.k {
            return if self.k < other.k { self } else { other };
        }
        if self.k == Kind::Cost {
            let newer = |r: &Record| (r.at, r.usage.values().map(Figures::tokens).sum::<u64>());
            return if newer(&other) > newer(&self) {
                other
            } else {
                self
            };
        }
        let rank = |r: &Record| {
            (
                r.inc.len(),
                r.who.src.is_none(),
                r.sess.clone(),
                r.at,
                r.end,
            )
        };
        let (a, b) = if rank(&self) <= rank(&other) {
            (self, other)
        } else {
            (other, self)
        };
        let known = a.ms.or(b.ms);
        let same = a.at == b.at && a.end == b.end;
        let (at, end) = (a.at.min(b.at), a.end.max(b.end));
        Record {
            v: a.v.max(b.v),
            k: a.k,
            id: a.id,
            at,
            end,
            prov: a.prov,
            model: a.model,
            plan: a.plan.or(b.plan),
            sess: a.sess.or(b.sess),
            run: a.run.or(b.run),
            agent: a.agent.or(b.agent),
            msg: a.msg.or(b.msg),
            who: Who {
                acct: a.who.acct.or(b.who.acct),
                task: a.who.task.or(b.who.task),
                stage: a.who.stage.or(b.who.stage),
                cons: a.who.cons.or(b.who.cons),
                src: a.who.src.or(b.who.src),
                by: a.who.by.or(b.who.by),
            },
            mark: a.mark.or(b.mark),
            ms: known.map(|ms| if same { ms } else { end - at }),
            input: a.input.max(b.input),
            out: a.out.max(b.out),
            cr: a.cr.max(b.cr),
            cw: a.cw.max(b.cw),
            cw1h: a.cw1h.max(b.cw1h),
            paid: a.paid.max(b.paid),
            price: a.price.max(b.price),
            inc: a.inc.into_iter().filter(|i| b.inc.contains(i)).collect(),
            usage: Usages::new(),
            from: None,
        }
    }
}
