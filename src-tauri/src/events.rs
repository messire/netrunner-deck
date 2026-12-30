//! The event pump of a connected server: its events to the webview as
//! `herdr://event`, and whether it is there.
//!
//! [`run`] is the whole loop, [`Wants`] decides what is asked for and when it
//! is tried again. Both know neither SSH nor Tauri: [`Link`] is the server,
//! [`Host`] is the app. What else follows a connection (one stream per node,
//! times and queues) comes in through these two and [`Wants`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

use crate::bridge::Cancel;
use crate::herdr::{HerdrError, How, Result};
use crate::node::{Nodes, Way};
use crate::runtime::SharedRuntime;
use crate::servers::{Registry, Status};

/// Subscriptions every Herdr build accepts (names must match Herdr's
/// `Subscription` enum exactly; one unknown name rejects the whole set).
const BASE_SUBSCRIPTIONS: &[&str] = &[
    "workspace.created",
    "workspace.updated",
    "workspace.renamed",
    "workspace.closed",
    "workspace.focused",
    "tab.created",
    "tab.closed",
    "tab.focused",
    "tab.renamed",
    "tab.moved",
    "pane.created",
    "pane.closed",
    "pane.updated",
    "pane.focused",
    "pane.agent_detected",
    // `pane.agent_status_changed` is per-pane (needs pane_id); status
    // changes also arrive as `pane_updated`, so it is not subscribed here.
    "layout.updated",
];

/// Fork-only (M1.5): coalesced output notifications with a content revision.
/// Upstream Herdr rejects the name, so the pump falls back to the base set.
const OUTPUT_SUBSCRIPTION: &str = "pane.output_changed";

/// What a server with the node stream is asked for: the stream has the rest.
const NODE_SUBSCRIPTIONS: &[&str] = &[
    "workspace.focused",
    "tab.focused",
    "pane.focused",
    OUTPUT_SUBSCRIPTION,
];

/// How long the events wait to hear whether the server has a node stream.
const WAY_TIMEOUT: Duration = Duration::from_secs(10);

/// Between two tries: so many steps, each with a look at `stop`.
const PAUSE_STEPS: u32 = 20;
const PAUSE_STEP: Duration = Duration::from_millis(100);

// ---- what is asked for, and when again (pure) --------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Set {
    Base,
    /// The base set and the output of panes.
    Full,
    Node,
}

impl Set {
    fn names(self) -> Vec<&'static str> {
        match self {
            Set::Base => BASE_SUBSCRIPTIONS.to_vec(),
            Set::Full => [BASE_SUBSCRIPTIONS, &[OUTPUT_SUBSCRIPTION]].concat(),
            Set::Node => NODE_SUBSCRIPTIONS.to_vec(),
        }
    }

    /// The node stream may come up later than the subscription: then the next
    /// event is the last of the full set.
    fn is_too_much(self, has_stream: impl FnOnce() -> bool) -> bool {
        self == Set::Full && has_stream()
    }
}

/// Why a try is over (other than `stop`).
#[derive(Debug)]
enum Ended {
    /// It asked for too much: a smaller set does.
    TooMuch,
    /// The webview takes no events.
    Unheard,
    Failed(HerdrError),
}

#[derive(Debug, PartialEq, Eq)]
enum Next {
    AtOnce,
    Pause,
    /// The server is told to be away, for this reason; then a pause.
    Offline(String),
}

/// What this connection may still ask the server for.
struct Wants {
    output: bool,
}

impl Wants {
    fn set(&self, has_stream: bool) -> Set {
        match (self.output, has_stream) {
            (false, _) => Set::Base,
            (true, false) => Set::Full,
            (true, true) => Set::Node,
        }
    }

    fn after(&mut self, ended: Ended) -> Next {
        match ended {
            Ended::TooMuch => Next::AtOnce,
            Ended::Unheard => Next::Pause,
            // Older server without the fork's output event: the pane view
            // keeps polling.
            Ended::Failed(err) if self.output && refuses_output(&err) => {
                tracing::warn!(%err, "server rejected {OUTPUT_SUBSCRIPTION}; subscribing without it");
                self.output = false;
                Next::AtOnce
            }
            Ended::Failed(err) => Next::Offline(err.to_string()),
        }
    }
}

/// The server does not know the output event. Told by the words, since the
/// code of an error does not come this far, and by the name that was refused:
/// the names it knows are listed after that. Any other refusal ("fell behind,
/// resubscribe") passes and says nothing about what the server can do.
fn refuses_output(err: &HerdrError) -> bool {
    let refused = format!("unknown variant `{OUTPUT_SUBSCRIPTION}`");
    matches!(err, HerdrError::Api { message, .. } if message.contains(&refused))
}

/// Why the events of a server ended is logged once, not at every try of the
/// hours it may be away.
#[derive(Default)]
struct LastLogged(Option<String>);

impl LastLogged {
    fn is_new(&mut self, why: &str) -> bool {
        let new = self.0.as_deref() != Some(why);
        if new {
            self.0 = Some(why.to_string());
        }
        new
    }

    /// The server was there meanwhile.
    fn reset(&mut self) {
        self.0 = None;
    }
}

// ---- the loop ----------------------------------------------------------------------

/// The part of a server that the pump talks to. `cancel` ends both at once.
trait Link {
    fn ping(&self, cancel: &Cancel) -> Result<Value>;
    /// As [`crate::runtime::Runtime::subscribe`].
    fn subscribe(
        &self,
        names: &[&str],
        cancel: &Cancel,
        on_event: &mut dyn FnMut(Value) -> bool,
    ) -> Result<()>;
}

impl Link for SharedRuntime {
    fn ping(&self, cancel: &Cancel) -> Result<Value> {
        let how = How {
            cancel: Some(cancel),
            ..Default::default()
        };
        self.call_with("ping", json!({}), how)
    }

    fn subscribe(
        &self,
        names: &[&str],
        cancel: &Cancel,
        on_event: &mut dyn FnMut(Value) -> bool,
    ) -> Result<()> {
        (**self).subscribe(names, cancel, on_event)
    }
}

/// The app around a pump.
trait Host {
    /// `false`: the server was let go of, or has another pump by now. Nothing
    /// was recorded, and this pump is over.
    fn status(&self, status: Status) -> bool;
    /// To the webview: the events have a gap.
    fn offline(&self, error: &str);
    /// To the webview; `false` when it takes none.
    fn event(&self, event: Value) -> bool;
    /// The server has just answered. Does it have a node stream? Waits for that
    /// to be known, but not for long.
    fn finds_stream(&self) -> bool;
    /// The same, as far as it is known now.
    fn has_stream(&self) -> bool;
}

/// Until `stop` is set and `cancel` comes (the server was disconnected). Each
/// round pings first, so the server's status (version, online/offline) is
/// current; a failed one is told and tried again after a pause made of `sleep`.
fn run(
    link: &impl Link,
    stop: &AtomicBool,
    cancel: &Cancel,
    host: &impl Host,
    sleep: impl Fn(Duration),
) {
    let over = || stop.load(Ordering::SeqCst);
    let mut wants = Wants { output: true };
    let mut logged = LastLogged::default();
    while !over() {
        let ping = link.ping(cancel);
        // (Its server may be connected anew by now, with a status of its own.)
        if over() || !host.status(Status::from_ping(&ping)) {
            return;
        }
        let ended = match ping {
            Err(err) => Ended::Failed(err),
            Ok(_) => {
                let set = wants.set(host.finds_stream());
                if over() {
                    return;
                }
                let mut why = Ended::Unheard;
                let result = link.subscribe(&set.names(), cancel, &mut |event| {
                    if over() {
                        return false;
                    }
                    logged.reset();
                    if !host.event(event) {
                        return false;
                    }
                    let too_much = set.is_too_much(|| host.has_stream());
                    if too_much {
                        why = Ended::TooMuch;
                    }
                    !too_much
                });
                result.map_or_else(Ended::Failed, |()| why)
            }
        };
        if over() {
            return;
        }
        match wants.after(ended) {
            Next::AtOnce => continue,
            Next::Pause => tracing::info!("the webview stopped accepting events; retrying"),
            Next::Offline(error) => {
                if logged.is_new(&error) {
                    tracing::warn!(%error, "herdr event stream ended; reconnecting");
                }
                if !host.status(Status::offline(error.clone())) {
                    return;
                }
                host.offline(&error);
            }
        }
        for _ in 0..PAUSE_STEPS {
            if over() {
                return;
            }
            sleep(PAUSE_STEP);
        }
    }
}

// ---- in the app --------------------------------------------------------------------

struct Window {
    app: AppHandle,
    server: String,
    /// Which pump of the server this is ([`Registry::set_status`]).
    stop: Arc<AtomicBool>,
}

impl Host for Window {
    fn status(&self, status: Status) -> bool {
        let registry = self.app.state::<Registry>();
        registry.set_status(&self.app, &self.server, &self.stop, status)
    }

    fn offline(&self, error: &str) {
        let payload = json!({ "server": self.server, "error": error });
        let _ = self.app.emit("herdr://offline", payload);
    }

    fn event(&self, mut event: Value) -> bool {
        if let Some(event) = event.as_object_mut() {
            event.insert("server".into(), json!(self.server));
        }
        self.app.emit("herdr://event", event).is_ok()
    }

    fn finds_stream(&self) -> bool {
        let node = self.app.state::<Nodes>().get(&self.server);
        node.is_some_and(|node| {
            node.reachable();
            node.wait_way(WAY_TIMEOUT) == Way::Node
        })
    }

    fn has_stream(&self) -> bool {
        let node = self.app.state::<Nodes>().get(&self.server);
        node.is_some_and(|node| node.way() == Way::Node)
    }
}

/// Start the pump of `server` on a thread of its own, until `stop` is set and
/// `cancel` comes.
pub fn start(
    app: AppHandle,
    server: String,
    rt: SharedRuntime,
    stop: Arc<AtomicBool>,
    cancel: Cancel,
) {
    let name = format!("herdr-events:{server}");
    let spawned = std::thread::Builder::new().name(name).spawn(move || {
        let _span = tracing::error_span!("events", %server).entered();
        let host = Window {
            app,
            server,
            stop: stop.clone(),
        };
        run(&rt, &stop, &cancel, &host, std::thread::sleep);
        tracing::info!("event pump stopped (server disconnected)");
    });
    if let Err(err) = spawned {
        tracing::warn!(%err, "could not start the event pump");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    fn refused(message: &str) -> HerdrError {
        HerdrError::Api {
            method: "events.subscribe".into(),
            message: message.into(),
        }
    }

    /// As deck-server and Herdr word it.
    fn no_output() -> HerdrError {
        refused(
            "invalid request: unknown variant `pane.output_changed`, expected one of \
             `workspace.created`, `pane.focused` at line 1 column 90",
        )
    }

    fn closed() -> HerdrError {
        HerdrError::Io(std::io::ErrorKind::UnexpectedEof.into())
    }

    /// One subscription of the script: its events (each heard or not), then its end.
    type Stream = Box<dyn FnOnce(&Stage, &mut dyn FnMut(Value) -> bool) -> Result<()>>;

    /// The server and the app around a pump on one thread. What happens is
    /// written down; the script over, the server is disconnected.
    #[derive(Default)]
    struct Stage {
        stop: AtomicBool,
        cancel: Cancel,
        pings: RefCell<VecDeque<Result<Value>>>,
        streams: RefCell<VecDeque<Stream>>,
        node: Cell<bool>,
        deaf: Cell<bool>,
        /// The registry has another pump of this server.
        superseded: Cell<bool>,
        /// Disconnected as soon as this is written down.
        ends_at: Cell<Option<&'static str>>,
        seen: RefCell<Vec<String>>,
    }

    impl Stage {
        fn with(streams: Vec<Stream>) -> Self {
            Stage {
                streams: RefCell::new(streams.into()),
                ..Stage::default()
            }
        }

        fn disconnect(&self) {
            self.stop.store(true, Ordering::SeqCst);
            self.cancel.cancel();
        }

        fn note(&self, what: impl Into<String>) {
            let what = what.into();
            if self.ends_at.get().is_some_and(|at| what.starts_with(at)) {
                self.disconnect();
            }
            self.seen.borrow_mut().push(what);
        }

        /// What was seen, a whole pause as one `pause`.
        fn play(&self) -> Vec<String> {
            let naps = Cell::new(0);
            run(self, &self.stop, &self.cancel, self, |step| {
                assert_eq!(step, PAUSE_STEP);
                naps.set(naps.get() + 1);
                if naps.get() % PAUSE_STEPS == 1 {
                    self.note("pause");
                }
            });
            self.seen.take()
        }
    }

    impl Link for Stage {
        fn ping(&self, _: &Cancel) -> Result<Value> {
            self.note("ping");
            let next = self.pings.borrow_mut().pop_front();
            next.unwrap_or_else(|| Ok(json!({ "version": "1", "protocol": 1 })))
        }

        fn subscribe(
            &self,
            names: &[&str],
            _: &Cancel,
            on_event: &mut dyn FnMut(Value) -> bool,
        ) -> Result<()> {
            let set = [Set::Base, Set::Full, Set::Node]
                .into_iter()
                .find(|set| set.names() == names);
            self.note(format!("subscribe {:?}", set.expect("a known set")));
            let next = self.streams.borrow_mut().pop_front();
            match next {
                Some(stream) => stream(self, on_event),
                None => {
                    self.disconnect();
                    let method = "events.subscribe".into();
                    Err(HerdrError::Cancelled { method })
                }
            }
        }
    }

    impl Host for Stage {
        fn status(&self, status: Status) -> bool {
            if self.superseded.get() {
                return false;
            }
            self.note(status.state);
            true
        }

        fn offline(&self, error: &str) {
            self.note(format!("gap: {error}"));
        }

        fn event(&self, event: Value) -> bool {
            self.note(event["event"].as_str().unwrap());
            !self.deaf.get()
        }

        fn finds_stream(&self) -> bool {
            self.note("way");
            self.has_stream()
        }

        fn has_stream(&self) -> bool {
            self.node.get()
        }
    }

    fn ends(events: &'static [&str], err: HerdrError) -> Stream {
        Box::new(move |_, on_event| {
            for event in events {
                if !on_event(json!({ "event": event })) {
                    return Ok(());
                }
            }
            Err(err)
        })
    }

    #[test]
    fn events_go_to_the_webview_and_a_cut_is_told_and_mended() {
        let stage = Stage::with(vec![ends(&["tab_created", "tab_closed"], closed())]);
        let gap = format!("gap: {}", closed());
        assert_eq!(
            stage.play(),
            [
                "ping",
                "online",
                "way",
                "subscribe Full",
                "tab_created",
                "tab_closed",
                "offline",
                &gap,
                "pause",
                // The output is still asked for.
                "ping",
                "online",
                "way",
                "subscribe Full"
            ]
        );
    }

    #[test]
    fn a_server_that_is_away_is_only_pinged_until_it_answers() {
        let stage = Stage::default();
        stage.pings.borrow_mut().extend([Err(closed())]);
        let seen = stage.play();
        let gap = format!("gap: {}", closed());
        let away = ["ping", "offline", "offline", &gap, "pause"];
        assert_eq!(seen[..5], away);
        assert_eq!(seen[5..], ["ping", "online", "way", "subscribe Full"]);
    }

    #[test]
    fn a_server_that_does_not_know_the_output_is_asked_at_once_without_it_and_never_again() {
        // A node stream does not help: its set has that name too.
        for (node, first) in [(false, "subscribe Full"), (true, "subscribe Node")] {
            let stage = Stage::with(vec![
                ends(&[], no_output()),
                ends(&["tab_created"], closed()),
            ]);
            stage.node.set(node);
            let gap = format!("gap: {}", closed());
            assert_eq!(
                stage.play(),
                [
                    "ping",
                    "online",
                    "way",
                    first,
                    "ping",
                    "online",
                    "way",
                    "subscribe Base",
                    "tab_created",
                    "offline",
                    &gap,
                    "pause",
                    "ping",
                    "online",
                    "way",
                    "subscribe Base"
                ]
            );
        }
    }

    #[test]
    fn a_passing_refusal_does_not_cost_the_output() {
        let behind = "event subscription fell behind retained history; resubscribe";
        let seen = Stage::with(vec![ends(&["tab_created"], refused(behind))]).play();
        let asked: Vec<_> = seen.iter().filter(|s| s.starts_with("subscribe")).collect();
        assert_eq!(asked, ["subscribe Full", "subscribe Full"]);
        assert!(seen.contains(&"pause".to_string()));
        assert!(seen
            .iter()
            .any(|s| s.starts_with("gap") && s.contains(behind)));
    }

    #[test]
    fn only_the_refused_name_says_that_the_output_is_unknown() {
        assert!(refuses_output(&no_output()));
        for other in [
            refused("unknown variant `tab.moved`, expected one of `pane.output_changed`"),
            refused("events_lost: pane.output_changed fell behind"),
            closed(),
            HerdrError::Shape("unknown variant `pane.output_changed`".into()),
        ] {
            assert!(!refuses_output(&other), "{other}");
        }
        // Without the output there is nothing left to give up.
        let mut wants = Wants { output: false };
        assert!(matches!(
            wants.after(Ended::Failed(no_output())),
            Next::Offline(_)
        ));
    }

    #[test]
    fn a_node_stream_makes_the_set_smaller_also_when_it_comes_late() {
        let stage = Stage::with(vec![Box::new(|stage, on_event| {
            assert!(on_event(json!({ "event": "tab_created" })));
            stage.node.set(true);
            assert!(!on_event(json!({ "event": "tab_closed" })));
            Ok(())
        })]);
        let seen = stage.play();
        assert_eq!(
            seen[3..],
            [
                "subscribe Full",
                "tab_created",
                "tab_closed",
                "ping",
                "online",
                "way",
                "subscribe Node"
            ]
        );
    }

    #[test]
    fn a_webview_that_takes_no_events_is_tried_again_after_a_pause() {
        let stage = Stage::with(vec![ends(&["tab_created", "tab_closed"], closed())]);
        stage.deaf.set(true);
        let seen = stage.play();
        // The server is not to blame: it stays online.
        assert_eq!(seen[4..7], ["tab_created", "pause", "ping"]);
    }

    #[test]
    fn a_disconnect_ends_the_pump_wherever_it_is_and_nothing_is_told_after_it() {
        for at in ["ping", "way", "subscribe", "tab_created", "pause"] {
            let stage = Stage::with(vec![ends(&["tab_created", "tab_closed"], closed())]);
            stage.ends_at.set(Some(at));
            assert!(stage.play().last().unwrap().starts_with(at), "{at}");
        }
        let stage = Stage::default();
        stage.pings.borrow_mut().extend([Err(closed())]);
        stage.ends_at.set(Some("ping"));
        assert_eq!(stage.play(), ["ping"]);
    }

    #[test]
    fn a_pump_whose_server_has_another_one_ends_without_a_word() {
        let stage = Stage::default();
        stage.superseded.set(true);
        assert_eq!(stage.play(), ["ping"]);
        // Also when that happens while it waits for events.
        let stage = Stage::with(vec![Box::new(|stage, _| {
            stage.superseded.set(true);
            Err(closed())
        })]);
        assert_eq!(stage.play().last().unwrap(), "subscribe Full");
    }

    #[test]
    fn a_reason_is_logged_again_only_after_another_or_after_events() {
        let mut logged = LastLogged::default();
        let hour = (0..1800).filter(|_| logged.is_new("not reachable")).count();
        assert_eq!(hour, 1);
        assert!(logged.is_new("refused") && !logged.is_new("refused"));
        assert!(logged.is_new("not reachable"));
        logged.reset();
        assert!(logged.is_new("not reachable"));
    }

    #[test]
    fn only_the_full_set_has_the_output_beside_the_base() {
        let (base, full) = (Set::Base.names(), Set::Full.names());
        assert!(!base.contains(&OUTPUT_SUBSCRIPTION));
        assert!(!base.contains(&"tab.updated"), "not a Herdr event");
        assert!(
            !base.contains(&"pane.agent_status_changed"),
            "per-pane only"
        );
        assert_eq!(full.split_last(), Some((&OUTPUT_SUBSCRIPTION, &base[..])));
    }
}
