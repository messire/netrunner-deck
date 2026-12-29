//! Which provider, account and model take a task; or until when it waits, or
//! why never. No step looks at quality or cost: there is no data for one yet.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::policy::Decision;
use crate::task::Switch;

/// So many changes an hour and a task, counted in `Task::switches` on disk.
pub const SWITCHES_AN_HOUR: usize = 3;
pub const SWITCHES_A_TASK: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default)]
pub struct Choice {
    pub provider: String,
    /// `None`: this machine's login.
    pub account: Option<String>,
    pub model: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Need {
    /// Abilities by their words (`deck_agent::provider::Ability`).
    pub abilities: Vec<String>,
    /// Tokens of context it needs at least.
    pub context: Option<u64>,
    pub images: bool,
    /// `--fixed`: taken or waited for, never replaced.
    pub fixed: Option<Choice>,
    /// The role's order, then the project's: `<provider>` or `<provider>/<model>`.
    pub prefer: Vec<String>,
}

/// One way there is. The words are those of `deck_agent::provider`, which
/// this crate does not know; the glue turns them.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub choice: Choice,
    pub signed_in: bool,
    pub billing: Billing,
    pub limit: Limit,
    /// What is missing here is not known, and that is no yes.
    pub can: BTreeMap<String, bool>,
    pub context: Option<u64>,
    pub images: bool,
    /// Of the policy, for this task on this account and model.
    pub policy: Decision,
    /// Sessions that work on it now.
    pub running: u32,
    /// After refusals without a known end it rests until then.
    pub rest_until_ms: Option<u64>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Billing {
    Confirmed,
    Local,
    #[default]
    Unknown,
    Refused,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum Limit {
    HasRoom,
    UsedUp {
        until_ms: Option<u64>,
    },
    #[default]
    NotKnown,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    /// The user's order of `<provider>` or accounts.
    pub order: Vec<String>,
    pub switches: Vec<Switch>,
}

/// The answer of `route(need, candidates, facts, now)`, and of `deck.task.route`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Routed {
    #[serde(flatten)]
    pub way: Way,
    /// Always, also with a pick.
    pub rejected: Vec<Rejected>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "way", rename_all = "snake_case")]
pub enum Way {
    Pick {
        choice: Choice,
        why: Vec<String>,
    },
    Wait {
        until_ms: Option<u64>,
        on: Vec<Choice>,
        why: Vec<String>,
    },
    /// Nothing that passes by itself would change it.
    Never {
        why: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rejected {
    pub choice: Choice,
    pub why: String,
}

/// The boundary to the router.
pub type Route = fn(&Need, &[Candidate], &Facts, u64) -> Routed;

/// Why it may not change hands once more; `None`: it may.
pub fn used_up(switches: &[Switch], now: u64) -> Option<String> {
    let hour = |s: &&Switch| now.saturating_sub(s.at_ms) < 3_600_000;
    if switches.len() >= SWITCHES_A_TASK {
        return Some(format!("it changed hands {} times", switches.len()));
    }
    let n = switches.iter().filter(hour).count();
    (n >= SWITCHES_AN_HOUR).then(|| format!("it changed hands {n} times within the hour"))
}

/// When the hour's changes are fewer again.
fn hour_over(switches: &[Switch]) -> Option<u64> {
    let oldest = switches.iter().rev().nth(SWITCHES_AN_HOUR - 1)?;
    (switches.len() < SWITCHES_A_TASK).then(|| oldest.at_ms + 3_600_000)
}

/// Why a way is not taken.
enum No {
    /// It may be by itself, or once somebody signs in: until when, if known.
    Now(String, Option<u64>),
    /// Only a decision or another program changes it.
    Never(String),
}

/// First what may not or cannot take the task, then what is asked for by name,
/// then the order: preference, known room, fewer at work, the user's order.
/// Neither quality nor cost is a step.
pub fn route(need: &Need, all: &[Candidate], facts: &Facts, now: u64) -> Routed {
    // Once it changed hands too often it stays where it is, unless the user
    // says where to.
    let stays = used_up(&facts.switches, now)
        .filter(|_| need.fixed.is_none())
        .and_then(|why| Some((why, facts.switches.last()?.to.clone())));
    let (mut good, mut rejected, mut waits, mut nevers) = (vec![], vec![], vec![], vec![]);
    for c in all {
        let no = if need.fixed.as_ref().is_some_and(|f| !is(f, &c.choice)) {
            Some(No::Never("another one is fixed for this task".into()))
        } else if let Some((why, _)) = stays.as_ref().filter(|(_, last)| *last != c.choice) {
            let why = format!("{why}, and may not once more");
            Some(match hour_over(&facts.switches) {
                Some(until) => No::Now(why, Some(until)),
                None => No::Never(why),
            })
        } else {
            refuses(need, c, now)
        };
        let why = match no {
            None => {
                good.push(c);
                continue;
            }
            Some(No::Now(why, until)) => {
                waits.push((c.choice.clone(), until, why.clone()));
                why
            }
            Some(No::Never(why)) => {
                nevers.push(format!("{}: {why}", name(&c.choice)));
                why
            }
        };
        rejected.push(Rejected {
            choice: c.choice.clone(),
            why,
        });
    }
    let place = |list: &[String], c: &Choice| list.iter().position(|w| named(w, c));
    let last = |p: Option<usize>| p.unwrap_or(usize::MAX);
    // The first of equals: the order they came in.
    let best = good.iter().min_by_key(|c| {
        (
            last(place(&need.prefer, &c.choice)),
            !has_room(&c.limit),
            c.running,
            last(place(&facts.order, &c.choice)),
        )
    });
    let way = if let Some(c) = best {
        let mut why = Vec::new();
        if need.fixed.is_some() {
            why.push("it is fixed for this task".to_string());
        }
        if let Some((times, _)) = &stays {
            why.push(format!("{times}: it stays where it is"));
        }
        if place(&need.prefer, &c.choice).is_some() {
            why.push("the role or the project prefers it".into());
        }
        why.push(if has_room(&c.limit) {
            "it has room".into()
        } else {
            "how much room it has is not known: one attempt at a time".into()
        });
        if good.len() == 1 && all.len() > 1 {
            why.push("no other one can take it now".into());
        }
        Way::Pick {
            choice: c.choice.clone(),
            why,
        }
    } else if waits.is_empty() {
        if all.is_empty() {
            nevers.push("no provider is there".into());
        }
        Way::Never { why: nevers }
    } else {
        Way::Wait {
            until_ms: waits.iter().filter_map(|(_, until, _)| *until).min(),
            why: waits
                .iter()
                .map(|(c, _, why)| format!("{}: {why}", name(c)))
                .collect(),
            on: waits.into_iter().map(|(c, ..)| c).collect(),
        }
    };
    Routed { way, rejected }
}

fn has_room(limit: &Limit) -> bool {
    *limit == Limit::HasRoom
}

/// Is `c` what `asked` asks for? What it does not name may be any.
fn is(asked: &Choice, c: &Choice) -> bool {
    let same = |a: &Option<String>, b: &Option<String>| a.is_none() || a == b;
    asked.provider == c.provider && same(&asked.account, &c.account) && same(&asked.model, &c.model)
}

/// `<provider>`, `<provider>/<model>` or an account.
fn named(word: &str, c: &Choice) -> bool {
    word == c.provider
        || c.account.as_deref() == Some(word)
        || word
            .split_once('/')
            .is_some_and(|(p, m)| p == c.provider && c.model.as_deref() == Some(m))
}

pub fn name(c: &Choice) -> String {
    match &c.model {
        Some(m) => format!("{}/{m}", c.provider),
        None => c.provider.clone(),
    }
}

fn refuses(need: &Need, c: &Candidate, now: u64) -> Option<No> {
    let never = |why: String| Some(No::Never(why));
    match &c.policy {
        Decision::Allowed { .. } => {}
        Decision::Denied { why, .. } => return never(why.clone()),
        Decision::Ask { rule, .. } => return never(format!("the policy asks first ({rule})")),
    }
    match c.billing {
        Billing::Confirmed | Billing::Local => {}
        Billing::Unknown if c.signed_in => {
            return never("whether it would cost extra is not known".into())
        }
        Billing::Unknown => {}
        Billing::Refused => return never("it may cost extra, and nothing here buys".into()),
    }
    for a in &need.abilities {
        match c.can.get(a) {
            Some(true) => {}
            Some(false) => return never(format!("it cannot: {a}")),
            None => return never(format!("whether it can is not known: {a}")),
        }
    }
    if need.images && !c.images {
        return never("it reads no pictures".into());
    }
    if let Some(needs) = need.context {
        match c.context {
            Some(has) if has >= needs => {}
            Some(has) => return never(format!("its context is {has} tokens, {needs} are needed")),
            None => return never("the size of its context is not known".into()),
        }
    }
    if !c.signed_in {
        return Some(No::Now("nobody is signed in".into(), None));
    }
    if let Some(until) = c.rest_until_ms.filter(|t| now < *t) {
        let why = "it refused a moment ago and is left alone for a while";
        return Some(No::Now(why.into(), Some(until)));
    }
    match &c.limit {
        Limit::HasRoom => None,
        Limit::UsedUp { until_ms: None } => Some(No::Now(
            "it is used up, until when is not known".into(),
            None,
        )),
        Limit::UsedUp { until_ms: Some(t) } if now < *t => {
            Some(No::Now("it is used up".into(), Some(*t)))
        }
        // Past its reset nobody has seen yet that there is room.
        Limit::UsedUp { .. } | Limit::NotKnown if c.running > 0 => Some(No::Now(
            "how much room it has is not known, and one works there already".into(),
            None,
        )),
        Limit::UsedUp { .. } | Limit::NotKnown => None,
    }
}

/// What a refusal of the provider's means for the task: a pause on the same one
/// changes no hands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Then {
    /// The same one again after a while.
    Again,
    /// Another account, or wait for this one.
    DropAccount,
    /// Another model.
    DropModel,
}

/// `word`: one of `deck_agent::provider::Fault`. One that is not known is no
/// reason to go elsewhere.
pub fn then(word: &str) -> Then {
    match word {
        "limit" | "auth" => Then::DropAccount,
        "denied" => Then::DropModel,
        _ => Then::Again,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(provider: &str, model: Option<&str>) -> Choice {
        Choice {
            provider: provider.into(),
            account: None,
            model: model.map(Into::into),
        }
    }
    fn way(provider: &str) -> Candidate {
        Candidate {
            choice: choice(provider, None),
            signed_in: true,
            billing: Billing::Confirmed,
            limit: Limit::HasRoom,
            can: [("tools".to_string(), true)].into(),
            context: Some(200_000),
            images: true,
            policy: Decision::ALLOWED,
            running: 0,
            rest_until_ms: None,
        }
    }
    fn picks(need: &Need, all: &[Candidate], facts: &Facts) -> String {
        match route(need, all, facts, 1000).way {
            Way::Pick { choice, why } => {
                assert!(!why.is_empty());
                name(&choice)
            }
            Way::Wait { until_ms, .. } => format!("wait {until_ms:?}"),
            Way::Never { why } => {
                assert!(!why.is_empty());
                "never".into()
            }
        }
    }

    #[test]
    fn what_may_not_or_cannot_is_never_taken_and_said() {
        let need = Need {
            abilities: vec!["tools".into()],
            context: Some(100_000),
            images: true,
            ..Default::default()
        };
        let denied = Decision::Denied {
            why: "the project is not for it".into(),
            instead: None,
        };
        let asks = Decision::Ask {
            rule: "r".into(),
            risk: "k".into(),
        };
        let with = |f: &dyn Fn(&mut Candidate)| {
            let mut c = way("codex");
            f(&mut c);
            c
        };
        for (c, said, came) in [
            (with(&|c| c.policy = denied.clone()), "not for it", "never"),
            (with(&|c| c.policy = asks.clone()), "asks first", "never"),
            (
                with(&|c| c.billing = Billing::Refused),
                "nothing here buys",
                "never",
            ),
            (
                with(&|c| c.billing = Billing::Unknown),
                "not known",
                "never",
            ),
            (with(&|c| c.can.clear()), "not known: tools", "never"),
            (
                with(&|c| _ = c.can.insert("tools".into(), false)),
                "cannot: tools",
                "never",
            ),
            (with(&|c| c.context = Some(9)), "9 tokens", "never"),
            (with(&|c| c.context = None), "not known", "never"),
            (with(&|c| c.images = false), "pictures", "never"),
            (with(&|c| c.signed_in = false), "signed in", "wait None"),
            (
                with(&|c| c.rest_until_ms = Some(5000)),
                "left alone",
                "wait Some(5000)",
            ),
            (
                with(&|c| {
                    c.limit = Limit::UsedUp {
                        until_ms: Some(7000),
                    }
                }),
                "used up",
                "wait Some(7000)",
            ),
            (
                with(&|c| c.limit = Limit::UsedUp { until_ms: None }),
                "used up",
                "wait None",
            ),
        ] {
            let all = [c.clone(), way("claude")];
            let r = route(&need, &all, &Facts::default(), 1000);
            assert!(matches!(&r.way, Way::Pick { choice, .. } if choice.provider == "claude"));
            assert_eq!(r.rejected.len(), 1);
            assert!(r.rejected[0].why.contains(said), "{:?}", r.rejected);
            assert_eq!(picks(&need, &[c], &Facts::default()), came, "{said}");
        }
        assert_eq!(picks(&need, &[], &Facts::default()), "never");
    }

    #[test]
    fn the_order_is_preference_room_fewer_and_the_user_s() {
        let (mut a, mut b) = (way("claude"), way("codex"));
        let none = Need::default();
        let of = |order: &[&str]| Facts {
            order: order.iter().map(|o| o.to_string()).collect(),
            ..Default::default()
        };
        assert_eq!(picks(&none, &[a.clone(), b.clone()], &of(&[])), "claude");
        assert_eq!(
            picks(&none, &[a.clone(), b.clone()], &of(&["codex"])),
            "codex"
        );
        b.running = 1;
        assert_eq!(
            picks(&none, &[a.clone(), b.clone()], &of(&["codex"])),
            "claude"
        );
        a.limit = Limit::NotKnown;
        assert_eq!(picks(&none, &[a.clone(), b.clone()], &of(&[])), "codex");
        let prefer = |w: &str| Need {
            prefer: vec![w.into()],
            ..Default::default()
        };
        assert_eq!(
            picks(&prefer("claude"), &[b.clone(), a.clone()], &of(&[])),
            "claude"
        );
        b.choice.model = Some("large".into());
        a.limit = Limit::HasRoom;
        let all = [a, b];
        assert_eq!(picks(&prefer("codex/large"), &all, &of(&[])), "codex/large");
        assert_eq!(picks(&prefer("codex/small"), &all, &of(&[])), "claude");
    }

    #[test]
    fn unknown_room_takes_one_at_a_time_and_used_up_ends_at_its_reset() {
        let none = Need::default();
        let mut c = way("codex");
        c.limit = Limit::NotKnown;
        assert_eq!(picks(&none, &[c.clone()], &Facts::default()), "codex");
        c.running = 1;
        assert_eq!(picks(&none, &[c.clone()], &Facts::default()), "wait None");
        c.limit = Limit::UsedUp {
            until_ms: Some(1000),
        };
        assert_eq!(picks(&none, &[c.clone()], &Facts::default()), "wait None");
        c.running = 0;
        assert_eq!(picks(&none, &[c.clone()], &Facts::default()), "codex");
        // The nearest of several resets.
        let mut d = way("claude");
        c.limit = Limit::UsedUp {
            until_ms: Some(9000),
        };
        d.limit = Limit::UsedUp {
            until_ms: Some(8000),
        };
        assert_eq!(picks(&none, &[c, d], &Facts::default()), "wait Some(8000)");
    }

    #[test]
    fn a_fixed_one_is_taken_or_waited_for() {
        let mut a = way("claude");
        let need = Need {
            fixed: Some(choice("claude", None)),
            prefer: vec!["codex".into()],
            ..Default::default()
        };
        let facts = Facts::default();
        assert_eq!(picks(&need, &[way("codex"), a.clone()], &facts), "claude");
        a.limit = Limit::UsedUp {
            until_ms: Some(9000),
        };
        assert_eq!(picks(&need, &[way("codex"), a], &facts), "wait Some(9000)");
        assert_eq!(picks(&need, &[way("codex")], &facts), "never");
    }

    #[test]
    fn it_does_not_go_round_in_circles() {
        let went = |to: &str| Switch {
            at_ms: 900,
            from: Choice::default(),
            to: choice(to, None),
            why: "limit".into(),
        };
        let facts = Facts {
            switches: vec![went("codex"), went("claude"), went("codex")],
            ..Default::default()
        };
        let mut codex = way("codex");
        let need = Need::default();
        assert_eq!(
            picks(&need, &[way("claude"), codex.clone()], &facts),
            "codex"
        );
        codex.limit = Limit::UsedUp {
            until_ms: Some(9000),
        };
        let all = [way("claude"), codex];
        assert_eq!(picks(&need, &all, &facts), "wait Some(9000)");
        // Not for ever: until the third change from the end is an hour old.
        let hour = 3_600_000;
        let waits = format!("wait Some({})", 900 + hour);
        assert_eq!(picks(&need, &all[..1], &facts), waits);
        // The same provider with an account is another way.
        let mut other = way("codex");
        other.choice.account = Some("codex:1".into());
        assert_eq!(picks(&need, &[other.clone()], &facts), waits);
        // Whom the user names it goes to.
        let named = Need {
            fixed: Some(other.choice.clone()),
            ..Default::default()
        };
        assert_eq!(picks(&named, &[other], &facts), "codex");
        let often = Facts {
            switches: vec![went("codex"); 8],
            ..Default::default()
        };
        assert_eq!(picks(&need, &all[..1], &often), "never");
        assert_eq!(then("network"), Then::Again);
        assert_eq!(
            (then("auth"), then("denied")),
            (Then::DropAccount, Then::DropModel)
        );
    }

    #[test]
    fn changes_are_counted_by_hour_and_by_task() {
        let at = |at_ms| Switch {
            at_ms,
            from: Choice::default(),
            to: Choice::default(),
            why: "limit".into(),
        };
        let hour = 3_600_000;
        assert_eq!(used_up(&[at(0), at(1), at(2)], hour + 3), None);
        assert!(used_up(&[at(0), at(1), at(2)], 5).is_some());
        // A clock that was put back forgets nothing.
        assert!(used_up(&[at(hour), at(hour), at(hour)], 5).is_some());
        let many: Vec<_> = (0..8).map(|n| at(n * hour)).collect();
        assert!(used_up(&many, 100 * hour).is_some());
    }
}
