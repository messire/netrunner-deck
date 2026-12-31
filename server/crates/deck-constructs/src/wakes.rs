//! What sets a bot to work, and what that costs while nothing changes (#222).
//! Pure: it describes any bot, refuses none and changes none. The trial looks
//! at the source twice, and here the two looks are compared.

use std::collections::BTreeMap;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::queue;
use crate::schedule;
use crate::spec::{Spec, Trigger};

/// Between the two looks of a trial: a time in whole seconds is another one
/// then. The programs of the tests have no clock.
pub(crate) const PAUSE: Duration = Duration::from_millis(if cfg!(test) { 0 } else { 1100 });
/// The second look only compares: it does not keep a trial for long.
pub(crate) const SECOND_MAX_S: u64 = 30;
const KEYS_TOLD: usize = 3;
const WHY_MAX: usize = 300;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// A program looks at the source.
    Check,
    /// A program listens to it.
    Live,
    /// Someone hands events in.
    Event,
    /// Its time alone.
    Time,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wakes {
    pub by: By,
    /// So often a day it asks the model at most though nothing changed; by a
    /// cron line: on a day it runs.
    pub idle_calls_per_day: u32,
    pub why: String,
}

pub fn wakes(spec: &Spec) -> Wakes {
    let by = match (&spec.trigger, &spec.work.check) {
        (Trigger::Live, _) => By::Live,
        (_, Some(_)) => By::Check,
        (Trigger::Event, None) => By::Event,
        // A queue without a check only gets what is handed to it.
        _ if spec.queue.is_some() => By::Event,
        _ => By::Time,
    };
    let rounds = schedule::rounds_a_day(&spec.trigger);
    let asks = spec.work.agent.is_some();
    let calls = match by {
        By::Time if asks => rounds.min(spec.limits.ai_per_day),
        _ => 0,
    };
    let mut why = match by {
        By::Check => "A program looks at the source",
        By::Live => "A program listens to the source",
        By::Event => "It works on the events it is handed",
        By::Time => "Its time alone sets it to work",
    }
    .to_string();
    why.push_str(&match (asks, by) {
        (false, _) => "; no step of it asks the model.".into(),
        (_, By::Time) => format!(
            ", so every round asks the model, also when nothing changed: up to {calls} calls a day."
        ),
        _ => "; only an event with a new key asks the model.".into(),
    });
    if spec.queue.is_some() {
        why.push_str(
            " An event that came with other data wakes a task that waits; one that waits without a time is looked at again after 10 minutes, then ever less often, and each time is a call.",
        );
    }
    Wakes {
        by,
        idle_calls_per_day: calls,
        why,
    }
}

/// What a look of the trial found: all of it, but the data as its digest.
#[derive(Debug, Default)]
pub(crate) struct Seen {
    pub cursor: Option<Value>,
    events: BTreeMap<String, (Option<String>, String)>,
}

impl Seen {
    /// One line of `check`. `Err`: an event that could not be read.
    pub fn hear(&mut self, spec: &Spec, line: &Value) -> Result<(), String> {
        if let Some(e) = line.get("event") {
            let e = queue::event(spec, e, 0)?;
            if spec.hears(e.author.as_deref()) {
                let data = crate::digest(e.data.to_string().as_bytes());
                self.events.insert(e.key, (e.wish.matters, data));
            }
        }
        if let Some(c) = line.get("cursor") {
            self.cursor = Some(c.clone());
        }
        Ok(())
    }
}

/// The second look beside the first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Idle {
    pub compared: bool,
    /// So much of the second look would have been work again.
    pub n: usize,
    /// The first keys of it.
    pub keys: Vec<String>,
    pub why: String,
}

/// `failed`: why the second look does not count. That fails no trial.
pub(crate) fn idle(spec: &Spec, first: &Seen, second: &Seen, failed: Option<String>) -> Idle {
    if let Some(why) = failed {
        return Idle {
            why: why.chars().take(WHY_MAX).collect(),
            ..Default::default()
        };
    }
    let again = |(key, (matters, data)): (&String, &(Option<String>, String))| {
        let wakes = match first.events.get(key) {
            None => true,
            // Without a queue a known key is never work again, whatever it brings.
            Some((m, d)) => {
                spec.queue.is_some()
                    && queue::is_news((m.as_deref(), d), (matters.as_deref(), data))
            }
        };
        wakes.then(|| key.clone())
    };
    let mut keys: Vec<String> = second.events.iter().filter_map(again).collect();
    let n = keys.len();
    keys.truncate(KEYS_TOLD);
    let why = if n == 0 {
        "a second look right after the first found nothing new"
    } else {
        "a second look right after the first found this to work on again. A busy source does that; \
else the time of the look is in a key, in `matters` or in `data`, and it works at every look for nothing"
    };
    Idle {
        compared: true,
        n,
        keys,
        why: why.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec(more: Value) -> Spec {
        let mut s = json!({
            "contract": 2, "name": "Atlas", "life": { "kind": "persistent" },
            "trigger": { "kind": "interval", "every_s": 60 }, "work": { "agent": { "prompt": "Do it." } },
        });
        for (k, v) in more.as_object().unwrap() {
            s[k] = v.clone();
        }
        Spec::parse(s).unwrap()
    }

    #[test]
    fn what_wakes_a_bot_and_what_a_quiet_day_costs() {
        let dir = std::env::temp_dir();
        let whole = json!({ "prompt": "Do it.", "workspace": dir });
        let check = json!(["sh", "c"]);
        let cron = |c: &str| json!({ "kind": "cron", "cron": c });
        for (more, by, calls) in [
            (json!({}), By::Time, 50),
            (json!({ "limits": { "ai_per_day": 5000 } }), By::Time, 1440),
            (json!({ "limits": { "ai_per_day": 0 } }), By::Time, 0),
            (
                json!({ "trigger": cron("*/30 9-17 * * 1-5") }),
                By::Time,
                18,
            ),
            (
                json!({ "trigger": { "kind": "interval", "every_s": 604_800 } }),
                By::Time,
                1,
            ),
            (json!({ "work": { "agent": whole } }), By::Time, 50),
            (
                json!({ "work": { "agent": { "prompt": "x" }, "check": check } }),
                By::Check,
                0,
            ),
            (
                json!({ "work": { "agent": whole, "check": check }, "queue": {} }),
                By::Check,
                0,
            ),
            (
                json!({ "work": { "agent": whole }, "queue": {} }),
                By::Event,
                0,
            ),
            (json!({ "trigger": { "kind": "event" } }), By::Event, 0),
            (
                json!({ "trigger": { "kind": "live" }, "work": { "agent": { "prompt": "x" }, "check": check } }),
                By::Live,
                0,
            ),
            (json!({ "work": { "check": check } }), By::Check, 0),
        ] {
            let w = wakes(&spec(more.clone()));
            assert_eq!((w.by, w.idle_calls_per_day), (by, calls), "{more}");
        }
        let time = wakes(&spec(json!({}))).why;
        assert!(
            time.contains("also when nothing changed: up to 50 calls a day"),
            "{time}"
        );
        let queue = wakes(&spec(
            json!({ "work": { "agent": whole, "check": check }, "queue": {} }),
        ));
        assert!(queue.why.contains("waits without a time"), "{}", queue.why);
        let script = wakes(&spec(json!({ "work": { "check": check } })));
        assert!(
            script.why.contains("no step of it asks the model"),
            "{}",
            script.why
        );
    }

    #[test]
    fn only_what_would_be_work_again_counts_as_a_difference() {
        let whole = json!({ "prompt": "Do it.", "workspace": std::env::temp_dir() });
        let queue = spec(json!({ "work": { "agent": whole, "check": ["sh", "c"] }, "queue": {} }));
        let plain = spec(json!({ "work": { "agent": { "prompt": "x" }, "check": ["sh", "c"] } }));
        let look = |s: &Spec, events: Vec<Value>| {
            let mut seen = Seen::default();
            for e in events {
                seen.hear(s, &json!({ "event": e })).unwrap();
            }
            seen
        };
        let at = |t: u64| json!({ "key": "a", "data": { "polled": t } });
        let marked = |t: u64, m: &str| json!({ "key": "a", "data": { "polled": t }, "matters": m });
        for (s, one, two, n) in [
            (&queue, at(1), at(1), 0),
            (&queue, at(1), at(2), 1),
            (&plain, at(1), at(2), 0),
            (&queue, marked(1, "open"), marked(2, "open"), 0),
            (&queue, marked(1, "open"), marked(1, "merged"), 1),
            // On one side only: the data decides, as before.
            (&queue, at(1), marked(1, "open"), 0),
            (&queue, at(1), marked(2, "open"), 1),
            (&plain, at(1), json!({ "key": "b" }), 1),
        ] {
            let i = idle(s, &look(s, vec![one]), &look(s, vec![two]), None);
            assert_eq!((i.compared, i.n), (true, n), "{i:?}");
        }
        let many = (0..9).map(|n| json!({ "key": format!("k{n}") })).collect();
        let i = idle(&plain, &look(&plain, vec![]), &look(&plain, many), None);
        assert_eq!((i.n, i.keys.len()), (9, 3));
        let i = idle(
            &plain,
            &Seen::default(),
            &Seen::default(),
            Some("away".into()),
        );
        assert_eq!((i.compared, i.n, i.why.as_str()), (false, 0, "away"));
    }
}
