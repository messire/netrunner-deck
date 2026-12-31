//! How much of the spend is known to be somebody's, and of the other part
//! why it is not: the first link that is missing (#163).

use crate::record::Record;
use crate::wire::{Attribution, Share, Unknown};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// No server noted anything of its conversation until then.
    NoNote,
    Message,
    Chain,
    Agent,
    Service,
    Rest,
}

/// A call, or a rest, that lacks its consumer, its task or its stage.
#[derive(Debug, Clone, Copy)]
pub struct Gap {
    pub at: u64,
    why: Why,
    part: Share,
    /// In the order of the three.
    lacks: [bool; 3],
}

/// `None`: all three are known.
pub fn gap(r: &Record, is_rest: bool) -> Option<Gap> {
    let lacks = [&r.who.cons, &r.who.task, &r.who.stage].map(Option::is_none);
    if lacks == [false; 3] {
        return None;
    }
    let of_component = |c: &str| c.starts_with("component/");
    let why = if is_rest {
        Why::Rest
    } else if r.who.cons.as_deref().is_some_and(of_component) {
        Why::Service
    } else if r.msg.is_some() {
        // A message has a stage, and a task if its sender's is known.
        if r.who.task.is_none() {
            Why::Chain
        } else {
            Why::Agent
        }
    } else if r.who.cons.is_some() {
        Why::Message
    } else {
        Why::NoNote
    };
    Some(Gap {
        at: r.at,
        why,
        part: Share {
            calls: u64::from(!is_rest),
            tokens: r.figures().tokens(),
        },
        lacks,
    })
}

fn add(to: &mut Share, part: Share) {
    to.calls += part.calls;
    to.tokens += part.tokens;
}

/// `whole`: all there is, `gaps` among it. `began`: since when servers take
/// notes here.
pub fn attribution(whole: Share, gaps: &[Gap], began: Option<u64>) -> Attribution {
    let mut lost = [Share::default(); 3];
    let mut unknown = Unknown::default();
    for g in gaps {
        for (sum, is) in lost.iter_mut().zip(g.lacks) {
            if is {
                add(sum, g.part);
            }
        }
        let to = match g.why {
            Why::NoNote if began.is_none_or(|b| g.at < b) => &mut unknown.before,
            Why::NoNote => &mut unknown.unseen,
            Why::Message => &mut unknown.message,
            Why::Chain => &mut unknown.chain,
            Why::Agent => &mut unknown.agent,
            Why::Service => &mut unknown.service,
            Why::Rest => &mut unknown.rest,
        };
        add(to, g.part);
    }
    let [consumer, task, stage] = lost.map(|l| Share {
        calls: whole.calls.saturating_sub(l.calls),
        tokens: whole.tokens.saturating_sub(l.tokens),
    });
    Attribution {
        consumer,
        task,
        stage,
        unknown,
    }
}
