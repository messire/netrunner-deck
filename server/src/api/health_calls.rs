//! What the server's own handlers take (ADR 0020, "A call taken apart"): how
//! long a call waited until it was handled, ran, and was written, by group of
//! methods. `health.rs` takes it from here.
//!
//! A connection is one thread and one request, so what belongs to the call is
//! with its thread ([`NOW`]). Streams, and calls that wait for something to
//! happen or for a model, are no calls: they are long on purpose.

use std::cell::RefCell;
use std::fmt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use deck_health::meter::{Meter, Open, OpenCalls};
use deck_health::wire::{group_of, Calls, Group, Part};
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, Visitor};

/// What a client follows as long as it likes.
const STREAMS: &[&str] = &[
    "events.subscribe",
    "deck.agent.node",
    "deck.agent.chat",
    "deck.agent.subscribe",
];

/// Those that stay with an agent's host or an SSH agent, or wait for an event,
/// another node or a model.
const WAITS: &[&str] = &[
    "deck.agent.host",
    "deck.agent.inbox",
    "server.ssh_agent.register",
    "events.wait",
    "agent.wait",
    "agent.prompt",
    "pane.wait_for_output",
    "deck.construct.relay.ask",
    "deck.ask",
    "deck.persona.preview",
    "deck.learn.from",
];

static CONNS: AtomicUsize = AtomicUsize::new(0);
static STREAMING: AtomicUsize = AtomicUsize::new(0);

fn meter() -> &'static Arc<Meter> {
    static METER: OnceLock<Arc<Meter>> = OnceLock::new();
    METER.get_or_init(Default::default)
}

/// `wait`, `run` and `write` of each group since the last time: the engine's
/// minute.
pub(crate) fn take() -> Vec<Calls> {
    meter().take()
}

/// Those of the minute that is not over.
pub(crate) fn look() -> Vec<Calls> {
    meter().look()
}

/// The calls that have no answer yet, without streams and waits.
pub(crate) fn open_calls() -> OpenCalls {
    meter().open_calls()
}

/// Connections there are, streams among them.
pub(crate) fn conns() -> usize {
    CONNS.load(Ordering::Relaxed)
}

pub(crate) fn streams() -> usize {
    STREAMING.load(Ordering::Relaxed)
}

/// One more, until it is dropped.
struct Counted(&'static AtomicUsize);

impl Counted {
    fn new(of: &'static AtomicUsize) -> Counted {
        of.fetch_add(1, Ordering::Relaxed);
        Counted(of)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

/// The connection of this thread.
#[derive(Default)]
struct Now {
    accepted: Option<Instant>,
    /// In the queue of the app thread, all its requests together.
    queued: Duration,
    writing: Duration,
}

thread_local!(static NOW: RefCell<Now> = RefCell::default());

/// Handles one connection that was `accepted` then, on its thread.
pub(super) fn connection<T>(accepted: Instant, handle: impl FnOnce() -> T) -> T {
    let _one = Counted::new(&CONNS);
    NOW.with_borrow_mut(|now| {
        *now = Now {
            accepted: Some(accepted),
            ..Now::default()
        }
    });
    handle()
}

/// The request of this thread's connection, from its line until it is dropped.
pub(super) struct Handled {
    call: Option<(Group, Open, Instant, Duration)>,
    _stream: Option<Counted>,
}

/// The whole request `line` is here and is handled now.
pub(super) fn handled(line: &str) -> Handled {
    let began = Instant::now();
    let method = method_of(line);
    let is = |all: &[&str]| method.as_deref().is_some_and(|m| all.contains(&m));
    let stream = is(STREAMS);
    let call = method.as_deref().filter(|_| !stream && !is(WAITS));
    let accepted = NOW.with_borrow_mut(|now| {
        (now.queued, now.writing) = Default::default();
        now.accepted.take().unwrap_or(began)
    });
    Handled {
        call: call.map(|method| {
            let waited = began.saturating_duration_since(accepted);
            let group = group_of(method);
            (group, meter().open(group), began, waited)
        }),
        _stream: stream.then(|| Counted::new(&STREAMING)),
    }
}

impl Drop for Handled {
    fn drop(&mut self) {
        let Some((group, _open, began, waited)) = self.call.take() else {
            return;
        };
        let whole = began.elapsed();
        let (queued, writing) = NOW.with_borrow(|now| (now.queued, now.writing));
        let us = |d: Duration| d.as_micros() as u64;
        let run = whole.saturating_sub(queued).saturating_sub(writing);
        let parts = [
            (Part::Wait, us(waited + queued)),
            (Part::Run, us(run)),
            (Part::Write, us(writing)),
        ];
        meter().parts(group, &parts);
    }
}

/// Writes to the client in `write`: it may be slow to take it.
pub(super) fn writing<T>(write: impl FnOnce() -> T) -> T {
    let began = Instant::now();
    let written = write();
    NOW.with_borrow_mut(|now| now.writing += began.elapsed());
    written
}

/// A request in the queue of the app thread; the same on both sides of it.
#[derive(Clone)]
pub(crate) struct Queued {
    since: Instant,
    taken: Arc<OnceLock<Duration>>,
}

impl Queued {
    pub(super) fn new() -> Queued {
        Queued {
            since: Instant::now(),
            taken: Arc::default(),
        }
    }

    /// The app thread turns to it (for the first time, if more than once).
    pub(crate) fn taken(&self) {
        let _ = self.taken.set(self.since.elapsed());
    }

    /// The request is answered or given up: what it waited is of this
    /// thread's call. One the app thread never came to waited until now.
    pub(super) fn over(self) {
        let waited = self.taken.get().copied();
        let waited = waited.unwrap_or_else(|| self.since.elapsed());
        NOW.with_borrow_mut(|now| now.queued += waited);
    }
}

/// The `method` of a request without reading the rest: its params may be long.
fn method_of(line: &str) -> Option<String> {
    struct Find<'a>(&'a mut Option<String>);
    impl<'de> Visitor<'de> for Find<'_> {
        type Value = ();
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("a request")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
            while let Some(key) = map.next_key::<String>()? {
                if key == "method" {
                    // (It stops here: that there is more is no matter.)
                    *self.0 = Some(map.next_value()?);
                    return Ok(());
                }
                map.next_value::<IgnoredAny>()?;
            }
            Ok(())
        }
    }
    impl<'de> DeserializeSeed<'de> for Find<'_> {
        type Value = ();
        fn deserialize<D: serde::Deserializer<'de>>(self, of: D) -> Result<(), D::Error> {
            of.deserialize_map(self)
        }
    }
    let mut method = None;
    let mut line = serde_json::Deserializer::from_str(line);
    let _ = Find(&mut method).deserialize(&mut line);
    method
}

#[cfg(test)]
mod tests {
    use super::*;

    const STEP: Duration = Duration::from_millis(40);

    /// The figures are the process's: another test's calls are of other groups.
    fn of(group: Group, part: Part) -> Option<Calls> {
        let mut all = look().into_iter();
        all.find(|c| c.group == group && c.part == part)
    }

    #[test]
    fn a_call_is_taken_apart_and_what_overlaps_counts_once() {
        let accepted = Instant::now();
        std::thread::spawn(move || {
            connection(accepted, || {
                std::thread::sleep(STEP);
                let _call = handled(r#"{"id":"1","method":"deck.usage.report","params":{}}"#);
                assert!(open_calls().n >= 1 && conns() >= 1);
                let queued = Queued::new();
                let app = queued.clone();
                std::thread::sleep(STEP);
                app.taken();
                std::thread::sleep(STEP * 3);
                app.taken();
                queued.over();
                writing(|| std::thread::sleep(STEP * 2));
            })
        })
        .join()
        .unwrap();
        let us = |part| Duration::from_micros(of(Group::Usage, part).unwrap().hist.max_us);
        assert!(us(Part::Wait) >= STEP * 2 && us(Part::Write) >= STEP * 2);
        assert!(us(Part::Run) >= STEP * 3 - Duration::from_millis(1));
        let sum = us(Part::Wait) + us(Part::Run) + us(Part::Write);
        assert!(sum <= accepted.elapsed());
    }

    #[test]
    fn streams_and_waits_are_no_calls() {
        for method in STREAMS.iter().chain(WAITS) {
            let line = format!(r#"{{"id":"1","method":"{method}","params":{{}}}}"#);
            assert!(handled(&line).call.is_none(), "{method}");
        }
        let stream = handled(r#"{"method":"deck.agent.node"}"#);
        assert!(streams() >= 1 && stream._stream.is_some());
        assert!(handled("no request").call.is_none());
        assert!(handled(r#"{"method":"ping"}"#).call.is_some());
    }

    #[test]
    fn the_method_is_found_wherever_it_stands() {
        for (line, method) in [
            (r#"{"id":"1","method":"ping","params":{}}"#, Some("ping")),
            (
                r#"{"params":{"method":"no"},"method":"ping"}"#,
                Some("ping"),
            ),
            (r#"{"method":"ping","params":"#, Some("ping")),
            (r#"{"method":7}"#, None),
            (r#"["method"]"#, None),
            ("", None),
        ] {
            assert_eq!(method_of(line).as_deref(), method, "{line}");
        }
    }
}
