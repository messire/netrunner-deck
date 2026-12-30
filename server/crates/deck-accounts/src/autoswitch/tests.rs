use super::*;
use crate::{HttpRequest, HttpResponse, Paths, USAGE_URL};
use serde_json::json;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const T0: u64 = 1_800_000_000_000;
const MIN: u64 = 60_000;
const HOUR: u64 = 60 * MIN;
const DAY: u64 = 24 * HOUR;

/// One window of a plan: this full until its reset, empty after it.
#[derive(Clone, Copy, Default)]
struct Window {
    pct: f64,
    reset: u64,
}

#[derive(Clone, Default)]
struct Plan {
    five: Window,
    week: Window,
    /// The endpoint answers with this status (and `Retry-After`) instead.
    fails: Option<(u16, Option<u64>)>,
    /// When it was asked for this account.
    asked: Vec<u64>,
}

type Hook = Box<dyn FnOnce() + Send>;

#[derive(Default)]
struct Net {
    now: AtomicU64,
    /// By access token.
    plans: Mutex<HashMap<String, Plan>>,
    /// Happens while the next answer from this address, or to this token, is
    /// on its way.
    meanwhile: Mutex<HashMap<&'static str, Hook>>,
    /// Requests on their way at this moment, and the most there ever were.
    open: AtomicU64,
    most: AtomicU64,
}

/// A time as the endpoint might say it, near enough for our parser.
fn at(ms: u64) -> String {
    format!("1970-01-01T00:00:{}+00:00", ms / 1000)
}

/// The usage endpoint of invented accounts.
#[derive(Clone, Default)]
struct Fake(Arc<Net>);

impl Http for Fake {
    fn request(&self, r: HttpRequest) -> Result<HttpResponse, String> {
        let open = self.0.open.fetch_add(1, Ordering::SeqCst) + 1;
        self.0.most.fetch_max(open, Ordering::SeqCst);
        let token = r
            .headers
            .iter()
            .find_map(|(_, v)| v.strip_prefix("Bearer "));
        for key in [r.url.as_str(), token.unwrap()] {
            let hook = self.0.meanwhile.lock().unwrap().remove(key);
            if let Some(hook) = hook {
                hook();
            }
        }
        self.0.open.fetch_sub(1, Ordering::SeqCst);
        if r.url != USAGE_URL {
            return Err("offline".into());
        }
        let now = self.0.now.load(Ordering::SeqCst);
        let mut plans = self.0.plans.lock().unwrap();
        let plan = plans.get_mut(token.unwrap()).unwrap();
        plan.asked.push(now);
        let window = |w: Window| match now < w.reset {
            true => {
                json!({ "utilization": w.pct, "resets_at": at(w.reset) })
            }
            false => json!({ "utilization": 0.0, "resets_at": null }),
        };
        let (status, retry_after) = plan.fails.unwrap_or((200, None));
        Ok(HttpResponse {
            status,
            body: json!({ "five_hour": window(plan.five), "seven_day": window(plan.week) })
                .to_string(),
            retry_after,
        })
    }
}

/// A machine with accounts a, b, c (in this order), its login on `a`, a
/// clock the test moves, and what deck-server's loop does on it.
struct World {
    net: Fake,
    paths: Paths,
    accounts: Accounts<Fake>,
    auto: AutoSwitch,
    /// Removed at the end, by the first server.
    root: Option<std::path::PathBuf>,
    /// Every login since the start: `a`, then where AUTO-SWITCH went.
    path: String,
    events: Vec<Value>,
}

fn login(paths: &Paths, name: &str) {
    let oauth = json!({ "accessToken": format!("secret-{name}"), "refreshToken": "secret-r", "expiresAt": T0 * 2 });
    let creds = json!({ "claudeAiOauth": oauth });
    crate::write_json(&paths.credentials(), &creds, true).unwrap();
    let who = json!({ "accountUuid": name, "emailAddress": format!("{name}@x") });
    crate::write_json(&paths.global_config, &json!({ "oauthAccount": who }), false).unwrap();
}

impl World {
    fn new() -> World {
        static N: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "deck-autoswitch-{}-{}-{}",
            std::process::id(),
            crate::now_ms(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let paths = Paths {
            store: root.join("store"),
            claude_home: root.join(".claude"),
            global_config: root.join(".claude.json"),
        };
        let net = Fake::default();
        net.0.now.store(T0, Ordering::SeqCst);
        let accounts = Accounts::new(paths.clone(), net.clone());
        for name in ["a", "b", "c"] {
            let plan = Plan::default();
            (net.0.plans.lock().unwrap()).insert(format!("secret-{name}"), plan);
            login(&paths, name);
            accounts.list_at(T0 - HOUR).unwrap();
        }
        accounts.switch_if(1, T0 - HOUR, |_| true).unwrap();
        let world = World {
            auto: AutoSwitch::new(&paths.store),
            net,
            paths,
            accounts,
            root: Some(root),
            path: "a".into(),
            events: Vec::new(),
        };
        world.settings(|_| {});
        world
    }

    fn settings(&self, f: impl FnOnce(&mut Settings)) {
        let mut s = Settings {
            order: ["a@x", "b@x", "c@x"].map(String::from).to_vec(),
            ..Settings::default()
        };
        f(&mut s);
        save(&self.auto.settings_path(), &s).unwrap();
    }

    fn now(&self) -> u64 {
        self.net.0.now.load(Ordering::SeqCst)
    }

    fn sleep(&self, ms: u64) {
        self.net.0.now.fetch_add(ms, Ordering::SeqCst);
    }

    fn plan(&self, name: &str, f: impl FnOnce(&mut Plan)) {
        let mut plans = self.net.0.plans.lock().unwrap();
        f(plans.get_mut(&format!("secret-{name}")).unwrap());
    }

    /// The account used up its 5-hour window, which is over at `reset`.
    fn full(&self, name: &str, reset: u64) {
        self.plan(name, |p| p.five = Window { pct: 100.0, reset });
    }

    fn asked(&self, name: &str) -> Vec<u64> {
        let plans = self.net.0.plans.lock().unwrap();
        plans[&format!("secret-{name}")].asked.clone()
    }

    fn check(&mut self) -> Decision {
        let (decision, changed) = self.auto.check(&self.accounts, || self.now()).unwrap();
        if let Decision::Move(m) = &decision {
            assert!(changed.unwrap().live_changed);
            self.path.push_str(m.to_email.trim_end_matches("@x"));
        }
        self.events.extend(decision.event(self.now(), 0));
        decision
    }

    /// The server's loop until `end`.
    fn run_to(&mut self, end: u64) {
        while self.now() < end {
            self.check();
            let wait = self.auto.next_check_in(self.now());
            assert!((1..=CHECK_EVERY_MS).contains(&wait));
            self.sleep(wait.min(end - self.now()));
        }
    }

    fn limit(&self, name: &str, until_ms: Option<u64>) {
        let email = format!("{name}@x");
        (self
            .auto
            .limit(&self.accounts, &email, self.now(), until_ms))
        .unwrap();
    }

    /// Happens while the next answer from (or to) `key` is on its way.
    fn meanwhile(&self, key: &'static str, hook: impl FnOnce() + Send + 'static) {
        let mut hooks = self.net.0.meanwhile.lock().unwrap();
        hooks.insert(key, Box::new(hook));
    }

    /// The other server of the same user (`--session`): its own memory, the
    /// same files.
    fn other_server(&self) -> World {
        World {
            net: self.net.clone(),
            paths: self.paths.clone(),
            accounts: Accounts::new(self.paths.clone(), self.net.clone()),
            auto: AutoSwitch::new(&self.paths.store),
            root: None,
            path: self.path.clone(),
            events: Vec::new(),
        }
    }

    fn refused(&self, name: &str) -> Option<Refused> {
        self.auto.state().refused.get(&format!("{name}@x")).cloned()
    }

    fn login(&self) -> String {
        let email = self.accounts.login_email().unwrap();
        email.trim_end_matches("@x").to_string()
    }

    fn restart(&mut self) {
        self.accounts = Accounts::new(self.paths.clone(), self.net.clone());
        self.auto = AutoSwitch::new(&self.paths.store);
    }

    /// A and B are used up one after the other: the machine is on C.
    fn on_c(a_reset: u64, b_reset: u64) -> World {
        let mut w = World::new();
        w.full("a", a_reset);
        w.run_to(T0 + 5 * MIN);
        assert_eq!(w.path, "ab");
        w.full("b", b_reset);
        w.run_to(T0 + 10 * MIN);
        assert_eq!(w.path, "abc");
        w
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if let Some(root) = &self.root {
            let _ = std::fs::remove_dir_all(root);
        }
    }
}

#[test]
fn a_restored_account_gets_the_machine_back_at_its_reset() {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 4 * HOUR);
    w.run_to(reset);
    assert_eq!(w.path, "abc", "not before");
    w.run_to(reset + 2_000);
    assert_eq!(w.path, "abca", "at once, though C is hardly used");
    let event = w.events.last().unwrap();
    assert_eq!(
        (&event["from"], &event["to"]),
        (&json!("c@x"), &json!("a@x"))
    );
    assert_eq!(event["returned"], true);
    assert_eq!(event["reason"], Reason::Return.text());
    assert_eq!(event["wait_until"], Value::Null);
    let first = w.events.first().unwrap();
    assert_eq!(
        (&first["returned"], &first["to"]),
        (&json!(false), &json!("b@x"))
    );
    assert!(!json!(w.events).to_string().contains("secret"));
    let state = std::fs::read_to_string(w.auto.state_path()).unwrap();
    assert!(!state.contains("secret"));
    // And there it stays, also when B is restored: no going round.
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abca");
}

#[test]
fn accounts_restored_one_after_the_other_are_climbed() {
    let mut w = World::on_c(T0 + 3 * HOUR, T0 + 2 * HOUR);
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abcba");
}

#[test]
fn accounts_restored_together_lead_straight_to_the_first() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 2 * HOUR);
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abca");
}

#[test]
fn the_first_account_stays_while_it_has_room() {
    let mut w = World::new();
    let five = Window {
        pct: 99.0,
        reset: T0 + 4 * HOUR,
    };
    w.plan("a", |p| p.five = five);
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "a");
    assert!(w.events.is_empty());
}

#[test]
fn a_window_still_full_keeps_the_account_out() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 30 * DAY);
    let week = Window {
        pct: LIMIT_PCT,
        reset: T0 + 2 * DAY,
    };
    w.plan("a", |p| p.week = week);
    w.run_to(T0 + 2 * DAY);
    assert_eq!(w.path, "abc", "5 hours are free, the week is not");
    w.run_to(T0 + 2 * DAY + 2_000);
    assert_eq!(w.path, "abca");
}

#[test]
fn with_no_account_left_it_waits_for_the_first_reset() {
    let mut w = World::on_c(T0 + 3 * HOUR, T0 + 2 * HOUR);
    w.full("c", T0 + 4 * HOUR);
    w.run_to(T0 + HOUR);
    assert_eq!(w.path, "abc");
    let event = w.events.last().unwrap();
    assert_eq!(
        (&event["to"], &event["from"]),
        (&Value::Null, &json!("c@x"))
    );
    assert_eq!(event["wait_until"], T0 + 2 * HOUR + 1_000);
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abcba");
}

#[test]
fn an_account_taken_out_is_no_goal() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 3 * HOUR);
    w.settings(|s| s.excluded = vec!["a@x".into()]);
    w.run_to(T0 + 6 * HOUR);
    assert_eq!(w.path, "abcb");
    // Put in again, it is.
    w.settings(|_| {});
    w.run_to(T0 + 7 * HOUR);
    assert_eq!(w.path, "abcba");
}

#[test]
fn switched_off_nothing_moves_and_nothing_is_asked() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 3 * HOUR);
    w.settings(|s| s.enabled = false);
    let asked = w.asked("a").len();
    w.run_to(T0 + 6 * HOUR);
    assert_eq!((w.path.as_str(), w.asked("a").len()), ("abc", asked));
    // A login changed meanwhile is noted all the same: no pause is left when
    // it is switched on again.
    login(&w.paths, "b");
    w.run_to(T0 + 7 * HOUR);
    w.settings(|_| {});
    w.check();
    assert_eq!(w.path, "abca");
}

#[test]
fn settings_that_cannot_be_read_are_not_the_default_ones() {
    let mut w = World::new();
    let path = w.auto.settings_path();
    // Never set: on, in no order.
    std::fs::remove_file(&path).unwrap();
    assert_eq!(load(&path), Ok((Settings::default(), false)));
    assert_eq!(w.auto.settings_reply().unwrap()["configured"], false);
    // Some fields only, as an older server or a hand wrote them.
    std::fs::write(&path, r#"{ "excluded": [" B@x "] }"#).unwrap();
    let some = Settings {
        excluded: vec!["b@x".into()],
        ..Settings::default()
    };
    assert_eq!(load(&path), Ok((some, true)));
    let set = w.auto.set_settings(&json!({ "enabled": false })).unwrap();
    assert_eq!(
        set,
        json!({ "enabled": false, "order": [], "excluded": ["b@x"], "configured": true })
    );

    let broken = r#"{ "enabled": false, "excluded": ["b@x"], }"#;
    std::fs::write(&path, broken).unwrap();
    let named = |e: String| assert!(e.contains(&path.display().to_string()), "{e}");
    named(load(&path).unwrap_err());
    named(w.auto.settings_reply().unwrap_err());
    let all = json!({ "enabled": true, "order": ["a@x"], "excluded": [] });
    named(w.auto.set_settings(&all).unwrap_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);

    // Nothing moves, however full it is; a login by the user is noted.
    w.full("a", T0 + 2 * HOUR);
    w.limit("a", None);
    w.run_to(T0 + HOUR);
    assert_eq!((w.path.as_str(), w.login()), ("a", "a".into()));
    w.settings(|_| {});
    w.run_to(T0 + HOUR + 5 * MIN);
    assert_eq!(w.path, "ab");
}

#[test]
fn a_new_order_counts_from_the_next_check() {
    let mut w = World::new();
    w.run_to(T0 + 5 * MIN);
    assert_eq!(w.path, "a");
    w.settings(|s| s.order = vec!["c@x".into(), "a@x".into()]);
    w.run_to(T0 + 6 * MIN);
    assert_eq!(w.path, "ac");
    // Not listed: after the listed ones, so no reason to go there.
    w.run_to(T0 + HOUR);
    assert_eq!(w.path, "ac");
}

#[test]
fn without_a_set_order_no_account_is_higher() {
    let mut w = World::new();
    std::fs::remove_file(w.auto.settings_path()).unwrap();
    // At the limit it goes on, to the next one of the list.
    w.full("a", T0 + 2 * HOUR);
    w.run_to(T0 + HOUR);
    assert_eq!(w.path, "ab");
    // A has room again: no reason to leave B.
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "ab");
    // The same with settings that name no order.
    w.settings(|s| s.order.clear());
    w.run_to(T0 + 13 * HOUR);
    assert_eq!(w.path, "ab");
}

#[test]
fn accounts_not_in_the_order_come_last_and_are_equal() {
    let mut w = World::new();
    w.settings(|s| s.order = vec!["c@x".into()]);
    w.plan("c", |p| p.fails = Some((500, None)));
    w.accounts.switch_if(2, w.now(), |_| true).unwrap();
    w.run_to(T0 + HOUR);
    assert_eq!(w.path, "a", "B stays, though A is above it in the list");
    w.plan("c", |p| p.fails = None);
    w.run_to(T0 + 2 * HOUR);
    assert_eq!(w.path, "ac", "a listed one is above both");
}

#[test]
fn a_refusal_without_its_reset_counts_for_a_short_time() {
    let mut w = World::new();
    w.run_to(T0 + 5 * MIN);
    let at = w.now();
    w.limit("a", None);
    w.check();
    assert_eq!(w.path, "ab", "whatever the figures say");
    assert_eq!(w.events.last().unwrap()["reason"], Reason::Reported.text());
    w.run_to(at + SHORT_MS - 1);
    assert_eq!(w.path, "ab");
    w.run_to(at + SHORT_MS + MIN);
    assert_eq!(w.path, "aba", "too many requests at once, or one model");
    // It refuses again: left alone for twice as long.
    let again = w.now();
    w.limit("a", None);
    w.limit("a", None);
    w.run_to(again + 2 * SHORT_MS - 1);
    assert_eq!(w.path, "abab");
    w.run_to(again + 2 * SHORT_MS + MIN);
    assert_eq!(w.path, "ababa");
    // Much later it is a new one.
    w.run_to(w.now() + FORGET_MS);
    w.limit("a", None);
    assert_eq!(w.refused("a").unwrap().wait(), SHORT_MS);
}

#[test]
fn a_refusal_holds_until_the_reset_the_session_named() {
    let mut w = World::new();
    w.check();
    w.limit("a", Some(T0 + 3 * HOUR));
    // The same refusal, said again without the time.
    w.limit("a", None);
    w.run_to(T0 + 3 * HOUR);
    assert_eq!(w.path, "ab");
    w.run_to(T0 + 3 * HOUR + 4 * MIN);
    assert_eq!(w.path, "aba", "with the first figures read after it");
}

#[test]
fn a_refusal_ends_when_the_figures_were_full_and_are_not_any_more() {
    for named in [Some(T0 + 6 * DAY), None] {
        let mut w = World::new();
        w.check();
        w.limit("a", named);
        w.full("a", T0 + HOUR);
        w.run_to(T0 + HOUR);
        assert_eq!(w.path, "ab");
        w.run_to(T0 + 2 * HOUR);
        assert_eq!(w.path, "aba");
    }
}

#[test]
fn accounts_that_all_refuse_are_not_gone_round() {
    let mut w = World::new();
    for name in ["a", "b", "c"] {
        let five = Window {
            pct: 50.0,
            reset: T0 + 9 * HOUR,
        };
        w.plan(name, |p| p.five = five);
    }
    w.check();
    // Each of them names a reset far off, while its figures show room.
    while w.now() < T0 + 4 * HOUR {
        w.limit(&w.login(), Some(T0 + 6 * DAY));
        w.run_to(w.now() + 3 * MIN);
    }
    assert!(w.path.starts_with("abc"));
    // Better tried than waited for, but ever more seldom.
    let tries = w.path.len() - 3;
    assert!((3..=15).contains(&tries), "{}", w.path);
    let stuck = w.events.iter().rfind(|e| e["to"].is_null()).unwrap();
    assert_eq!(stuck["wait_until"], T0 + 6 * DAY);
}

#[test]
fn with_nothing_else_left_a_barred_account_that_shows_room_is_tried() {
    let mut w = World::new();
    w.full("c", T0 + 9 * HOUR);
    w.check();
    w.limit("a", Some(T0 + 6 * DAY));
    w.run_to(T0 + 5 * MIN);
    assert_eq!(w.path, "ab");
    w.full("b", T0 + 9 * HOUR);
    w.run_to(T0 + SHORT_MS - 1);
    assert_eq!(w.path, "ab", "its figures may still lag behind");
    w.run_to(T0 + SHORT_MS + 4 * MIN);
    assert_eq!(w.path, "aba");
    // Not if they show none.
    let mut w = World::new();
    w.check();
    w.limit("a", Some(T0 + 6 * DAY));
    for name in ["a", "b", "c"] {
        w.full(name, T0 + 9 * HOUR);
    }
    w.run_to(T0 + 8 * HOUR);
    assert!(w.path == "ab" || w.path == "abc", "{}", w.path);
}

#[test]
fn a_refusal_counts_for_the_account_it_came_from() {
    let mut w = World::new();
    w.check();
    // The user signs in as B outside Deck; nothing has looked since.
    login(&w.paths, "b");
    // A turn that began on A ends on A's limit.
    w.limit("a", Some(T0 + 3 * HOUR));
    assert!(w.refused("a").is_some() && w.refused("b").is_none());
    assert_eq!(w.check(), Decision::Stay);
    w.run_to(T0 + HOUR);
    assert_eq!(
        (w.path.as_str(), w.login()),
        ("a", "b".into()),
        "B has room"
    );
    // And one that began on B on B's, before any check saw the new login.
    login(&w.paths, "c");
    w.limit("c", Some(T0 + 9 * HOUR));
    w.run_to(T0 + 2 * HOUR);
    assert_eq!(w.path, "ab", "after the pause it leaves C");
}

#[test]
fn a_refusal_while_switched_off_counts_when_it_is_on_again() {
    let mut w = World::new();
    w.check();
    w.settings(|s| s.enabled = false);
    w.accounts.switch_if(2, w.now(), |_| true).unwrap();
    w.limit("b", Some(T0 + 6 * DAY));
    w.run_to(T0 + 5 * MIN);
    assert_eq!((w.path.as_str(), w.login()), ("a", "b".into()));
    assert!(w.refused("a").is_none());
    w.settings(|_| {});
    w.check();
    assert_eq!(w.path, "aa");
    assert_eq!(w.events.last().unwrap()["reason"], Reason::Reported.text());
    assert!(!w.refused("b").unwrap().lifted);
}

#[test]
fn one_switch_for_reports_that_come_together() {
    let w = World::new();
    w.auto.check(&w.accounts, || w.now()).unwrap();
    let other = w.other_server();
    let moves = std::thread::scope(|s| {
        let one = |w: &World| {
            w.limit("a", None);
            w.auto.check(&w.accounts, || w.now()).unwrap().1.is_some()
        };
        let (w, other) = (&w, &other);
        let threads: Vec<_> = (0..8)
            .map(|i| s.spawn(move || one(if i % 2 == 0 { w } else { other })))
            .collect();
        let done = threads.into_iter().map(|t| t.join().unwrap());
        done.filter(|moved| *moved).count()
    });
    assert_eq!(moves, 1);
    assert_eq!(w.login(), "b");
}

/// Waits (at most a second) for something another thread does.
fn soon(done: impl Fn() -> bool) -> bool {
    let end = Instant::now() + Duration::from_secs(1);
    while !done() {
        if Instant::now() > end {
            return false;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    true
}

/// One check waits for the network while a second one starts, in the same
/// server or in another one; meanwhile `then` happens. Returns the most
/// requests that were on their way at once.
fn overlapping(w: &World, second: &World, then: impl FnOnce() + Send + 'static) -> u64 {
    let begun = Arc::new(AtomicU64::new(0));
    let (net, seen) = (w.net.clone(), begun.clone());
    w.net.0.most.store(0, Ordering::SeqCst);
    w.meanwhile(USAGE_URL, move || {
        assert!(soon(|| seen.load(Ordering::SeqCst) == 1));
        // Were it not held off, it would ask now.
        let end = Instant::now() + Duration::from_millis(200);
        while Instant::now() < end && net.0.most.load(Ordering::SeqCst) < 2 {
            std::thread::sleep(Duration::from_millis(2));
        }
        then();
    });
    std::thread::scope(|s| {
        s.spawn(|| w.auto.check(&w.accounts, || w.now()).unwrap());
        assert!(soon(|| w.net.0.open.load(Ordering::SeqCst) == 1));
        s.spawn(|| {
            let clock = || {
                let now = second.now();
                begun.store(1, Ordering::SeqCst);
                now
            };
            // It has begun, whether it reads the clock first or waits first.
            begun.store(1, Ordering::SeqCst);
            second.auto.check(&second.accounts, clock).unwrap()
        });
    });
    w.net.0.most.load(Ordering::SeqCst)
}

#[test]
fn checks_run_one_after_the_other_on_the_whole_machine() {
    let w = World::new();
    w.sleep(HOUR);
    assert_eq!(overlapping(&w, &w, || {}), 1);
    let other = w.other_server();
    w.sleep(HOUR);
    assert_eq!(overlapping(&w, &other, || {}), 1);
}

#[test]
fn what_another_process_locked_is_left_alone() {
    let w = World::new();
    for name in [
        "auto-switch.lock",
        "auto-switch-state.lock",
        "accounts.lock",
    ] {
        w.sleep(HOUR);
        let held = lock_file(&w.paths.store.join(name)).unwrap();
        std::thread::scope(|s| {
            let check = s.spawn(|| w.auto.check(&w.accounts, || w.now()).unwrap());
            std::thread::sleep(Duration::from_millis(100));
            assert!(!check.is_finished(), "{name}");
            drop(held);
        });
    }
}

#[test]
fn a_check_that_waited_long_does_not_take_what_is_new_for_a_clock_set_back() {
    let mut w = World::new();
    w.check();
    w.sleep(HOUR);
    let reset = w.now() + 6 * DAY;
    // The first check waits 20 minutes for its answer; in them A refuses.
    let (net, paths, store) = (w.net.clone(), w.paths.clone(), w.paths.store.clone());
    let then = move || {
        let now = net.0.now.fetch_add(20 * MIN, Ordering::SeqCst) + 20 * MIN;
        let accounts = Accounts::new(paths, net.clone());
        let auto = AutoSwitch::new(&store);
        auto.limit(&accounts, "a@x", now, Some(reset)).unwrap();
    };
    overlapping(&w, &w, then);
    assert_eq!(w.refused("a").unwrap().until_ms, Some(reset));
    assert_eq!(w.login(), "b");
    assert!(w.auto.paused_until(w.now()).is_some());
}

#[test]
fn a_time_a_little_ahead_is_no_clock_set_back() {
    let mut w = World::new();
    w.check();
    w.limit("a", Some(T0 + 6 * DAY));
    w.check();
    assert_eq!(w.path, "ab");
    // Put right by 4 minutes, or another server's clock reading.
    w.net.0.now.store(T0 - 4 * MIN, Ordering::SeqCst);
    w.check();
    assert_eq!(w.refused("a").unwrap().until_ms, Some(T0 + 6 * DAY));
    assert_eq!(w.auto.paused_until(w.now()), Some(T0 + PAUSE_MS));
}

#[test]
fn two_servers_of_one_user_know_the_same() {
    let mut w = World::new();
    w.check();
    let mut other = w.other_server();
    other.check();
    // One of them hears of the limit and switches.
    w.limit("a", Some(T0 + 3 * HOUR));
    w.check();
    assert_eq!(w.path, "ab");
    // The other knows of the pause, of the refusal and whose move it was.
    assert_eq!(other.auto.paused_until(w.now()), Some(T0 + PAUSE_MS));
    assert_eq!(other.auto.login(), Some(("b@x".into(), true)));
    while w.now() < T0 + 3 * HOUR {
        assert_eq!((w.check(), other.check()), (Decision::Stay, Decision::Stay));
        w.sleep(CHECK_EVERY_MS);
    }
    w.sleep(4 * MIN);
    assert!(matches!(other.check(), Decision::Move(_)));
    assert_eq!(w.check(), Decision::Stay);
    assert_eq!(w.auto.login(), Some(("a@x".into(), true)));
}

#[test]
fn a_login_changed_meanwhile_is_not_undone() {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 4 * HOUR);
    w.run_to(reset);
    w.sleep(1_000);
    // The user signs in as B while the figures for the move to A come.
    let paths = w.paths.clone();
    w.meanwhile(USAGE_URL, move || login(&paths, "b"));
    assert_eq!(w.check(), Decision::Stay);
    assert_eq!(w.login(), "b");
    assert!(w.auto.paused_until(w.now()).is_some());
}

#[test]
fn a_login_changed_after_the_decision_is_not_undone() {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 4 * HOUR);
    w.run_to(reset);
    w.sleep(1_000);
    // Another server has the login's lock when this one wants to switch, and
    // meanwhile the user signs in as B with `claude`.
    let paths = w.paths.clone();
    let (tell, held) = std::sync::mpsc::channel();
    let other = std::thread::spawn(move || {
        held.recv().unwrap();
        // The decision is made by now; if not, it already sees B.
        std::thread::sleep(Duration::from_millis(200));
        login(&paths, "b");
    });
    let path = w.paths.store.join("accounts.lock");
    let lock = Arc::new(Mutex::new(None));
    let keep = lock.clone();
    w.meanwhile(USAGE_URL, move || {
        *keep.lock().unwrap() = Some(lock_file(&path).unwrap());
        tell.send(()).unwrap();
    });
    let release = std::thread::spawn(move || {
        other.join().unwrap();
        lock.lock().unwrap().take();
    });
    assert_eq!(w.check(), Decision::Stay);
    release.join().unwrap();
    assert_eq!(w.login(), "b");
}

/// The next check decides for C -> A; `then` happens after that decision and
/// before the login changes: `claude` has just refreshed its tokens, so the
/// store asks whose they are when it is about to switch.
fn between_decision_and_switch(then: impl FnOnce(&World) -> Hook) -> World {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 4 * HOUR);
    w.run_to(reset);
    w.sleep(1_000);
    let (paths, net) = (w.paths.clone(), w.net.clone());
    w.meanwhile(USAGE_URL, move || {
        let mut plans = net.0.plans.lock().unwrap();
        let plan = plans["secret-c"].clone();
        plans.insert("secret-c2".into(), plan);
        let mut creds = crate::read_json(&paths.credentials()).unwrap().unwrap();
        creds["claudeAiOauth"]["accessToken"] = json!("secret-c2");
        crate::write_json(&paths.credentials(), &creds, true).unwrap();
    });
    let happened = Arc::new(AtomicU64::new(0));
    let (then, seen) = (then(&w), happened.clone());
    w.meanwhile("secret-c2", move || {
        then();
        seen.store(1, Ordering::SeqCst);
    });
    w.check();
    assert_eq!(happened.load(Ordering::SeqCst), 1);
    w
}

#[test]
fn what_changes_between_the_decision_and_the_switch_is_heeded() {
    // Nothing does: it goes to A.
    let w = between_decision_and_switch(|_| Box::new(|| {}));
    assert_eq!((w.path.as_str(), w.login()), ("abca", "a".into()));
    // The user switches it off.
    let w = between_decision_and_switch(|w| {
        let path = w.auto.settings_path();
        let off = Settings {
            enabled: false,
            ..Settings::default()
        };
        Box::new(move || save(&path, &off).unwrap())
    });
    assert_eq!((w.path.as_str(), w.login()), ("abc", "c".into()));
    // Or an edit by hand leaves the file broken.
    let w = between_decision_and_switch(|w| {
        let path = w.auto.settings_path();
        Box::new(move || std::fs::write(&path, "{").unwrap())
    });
    assert_eq!((w.path.as_str(), w.login()), ("abc", "c".into()));
    // Or puts C first.
    let w = between_decision_and_switch(|w| {
        let path = w.auto.settings_path();
        let order = Settings {
            order: vec!["c@x".into(), "a@x".into()],
            ..Settings::default()
        };
        Box::new(move || save(&path, &order).unwrap())
    });
    assert_eq!((w.path.as_str(), w.login()), ("abc", "c".into()));
    // Or a turn that still ran on A is refused, in another server at that.
    let w = between_decision_and_switch(|w| {
        let other = w.other_server();
        Box::new(move || {
            other.limit("a", Some(T0 + 6 * DAY));
        })
    });
    assert_eq!((w.path.as_str(), w.login()), ("abc", "c".into()));
}

#[test]
fn a_choice_of_the_user_holds_for_the_pause() {
    let mut w = World::new();
    w.run_to(T0 + 5 * MIN);
    let chosen = w.now();
    w.accounts.switch_if(3, chosen, |_| true).unwrap();
    w.check();
    assert_eq!(w.auto.paused_until(chosen), Some(chosen + PAUSE_MS));
    // Not even a refusal moves it before that.
    w.limit("c", Some(chosen + HOUR));
    w.run_to(chosen + PAUSE_MS);
    assert_eq!(w.path, "a");
    w.check();
    assert_eq!(w.path, "aa", "then the order counts");
}

#[test]
fn the_user_may_go_back_to_an_account_that_refused() {
    let mut w = World::new();
    w.check();
    w.limit("a", Some(T0 + 6 * DAY));
    w.check();
    assert_eq!(w.path, "ab");
    w.accounts.switch_if(1, w.now(), |_| true).unwrap();
    w.run_to(T0 + HOUR);
    assert_eq!(w.path, "ab", "it stays on A");
}

#[test]
fn a_reset_time_that_passed_is_no_proof() {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 30 * DAY);
    // The endpoint does not answer well when the time comes.
    for status in [500, 404] {
        w.plan("a", |p| p.fails = Some((status, None)));
        w.run_to(w.now() + 4 * HOUR);
        assert_eq!(w.path, "abc", "{status}");
    }
    // Or it says that the window goes on after all.
    w.plan("a", |p| p.fails = None);
    w.full("a", T0 + 10 * HOUR);
    w.run_to(T0 + 10 * HOUR);
    assert_eq!(w.path, "abc");
    w.run_to(T0 + 11 * HOUR);
    assert_eq!(w.path, "abca");
}

#[test]
fn a_login_that_no_longer_works_is_no_goal() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 30 * DAY);
    w.plan("a", |p| p.fails = Some((401, None)));
    w.run_to(T0 + 12 * HOUR);
    assert_eq!(w.path, "abc");
}

#[test]
fn the_reset_is_asked_about_once_and_not_against_a_refusal() {
    let reset = T0 + 2 * HOUR;
    let mut w = World::on_c(reset, T0 + 30 * DAY);
    // Refused just before the reset, for 10 minutes.
    w.run_to(reset - 5 * MIN);
    w.plan("a", |p| p.fails = Some((429, Some(600))));
    w.run_to(reset - MIN);
    w.plan("a", |p| p.fails = None);
    let refused = *w.asked("a").last().unwrap();
    w.run_to(refused + 600_000);
    assert_eq!(w.asked("a").last(), Some(&refused), "left alone");
    assert_eq!(w.path, "abc");
    w.run_to(refused + 600_000 + CHECK_EVERY_MS + 1);
    assert_eq!(w.path, "abca");

    // With no refusal: at the reset, long before the figures are due.
    let mut w = World::on_c(reset, T0 + 30 * DAY);
    w.run_to(reset + 2_000);
    let mut asked = w.asked("a");
    // The switch itself reads the new login's figures once more.
    asked.dedup();
    assert_eq!(asked.iter().filter(|at| **at >= reset).count(), 1);
    // Otherwise no more than every 3 minutes.
    let idle: Vec<_> = asked.iter().filter(|at| **at < reset).collect();
    assert!(idle.windows(2).skip(4).all(|w| w[1] - w[0] >= 3 * MIN));
}

#[test]
fn an_account_not_free_at_its_reset_is_asked_about_once_more() {
    // Not when its figures are due anyway.
    let reset = T0 + 2 * HOUR + MIN;
    type Late = fn(&mut Plan);
    // What the endpoint says at the reset: still full, or nothing useful.
    let cases: [Late; 3] = [
        |p| p.five.reset += 10_000,
        |p| p.fails = Some((500, None)),
        |p| p.fails = Some((404, None)),
    ];
    for late in cases {
        let mut w = World::on_c(reset, T0 + 30 * DAY);
        w.run_to(reset);
        // The reset it had named passes with this answer.
        w.plan("a", late);
        w.run_to(reset + 5_000);
        assert_eq!(w.path, "abc");
        w.plan("a", |p| (p.fails, p.five.reset) = (None, reset));
        w.run_to(reset + 40_000);
        assert_eq!(w.path, "abca");
    }
    // Once: a window that stays full is then asked about as ever.
    let mut w = World::on_c(reset, T0 + 30 * DAY);
    w.run_to(reset);
    w.plan("a", |p| p.fails = Some((404, None)));
    w.run_to(reset + 9 * MIN);
    let after = |at: &u64| at.checked_sub(reset).map(|ms| ms / 1000);
    let asked: Vec<_> = w.asked("a").iter().filter_map(after).collect();
    assert_eq!(asked, [1, 31, 211, 391], "s after the reset");
    // "Too many requests" is never asked against.
    let mut w = World::on_c(reset, T0 + 30 * DAY);
    w.run_to(reset);
    w.plan("a", |p| p.fails = Some((429, None)));
    w.run_to(reset + 3 * MIN);
    assert_eq!(w.asked("a").iter().filter_map(after).count(), 1);
}

#[test]
fn after_a_sleep_the_first_check_asks_again() {
    let mut w = World::on_c(T0 + 2 * HOUR, T0 + 4 * HOUR);
    w.check();
    w.sleep(9 * HOUR);
    w.check();
    assert_eq!(w.path, "abca");
    assert_eq!(w.asked("a").last(), Some(&w.now()));
}

#[test]
fn a_restarted_server_goes_on_where_it_was() {
    let mut w = World::new();
    w.check();
    w.limit("a", Some(T0 + 3 * HOUR));
    w.check();
    let pause = w.auto.paused_until(w.now());
    assert!(pause.is_some());
    w.restart();
    assert_eq!(w.auto.paused_until(w.now()), pause);
    w.run_to(T0 + 3 * HOUR);
    assert_eq!(w.path, "ab", "it knows that A refused");
    // Down at the reset: the first check finds it.
    w.sleep(HOUR);
    w.restart();
    w.check();
    assert_eq!(w.path, "aba");
}

#[test]
fn a_clock_set_back_blocks_nothing() {
    let mut w = World::new();
    w.check();
    w.limit("a", Some(T0 + 3 * HOUR));
    w.check();
    w.net.0.now.store(T0 - 30 * DAY, Ordering::SeqCst);
    assert_eq!(w.auto.paused_until(w.now()), None);
    w.run_to(T0 - 30 * DAY + 6 * HOUR);
    assert_eq!(w.path, "aba");
}

/// One entry of `Accounts::list`, figures read at T0.
fn acc(number: u32, email: &str, active: bool, five: f64, week: f64) -> Value {
    json!({ "number": number, "email": email, "active": active, "usageStatus": "ok", "usageAt": T0,
        "usage": { "fiveHour": { "pct": five }, "sevenDay": { "pct": week } } })
}

fn target(accounts: Vec<Value>, s: &Settings) -> Option<u32> {
    match decide(&json!({ "accounts": accounts }), s, &Auto::default(), T0) {
        Decision::Move(m) => Some(m.to),
        _ => None,
    }
}

#[test]
fn only_fresh_and_whole_figures_lead_back() {
    let to = |change: &dyn Fn(&mut Value)| {
        let mut a = acc(1, "a@x", false, 10.0, 10.0);
        change(&mut a);
        let order = Settings {
            order: vec!["a@x".into()],
            ..Settings::default()
        };
        target(vec![a, acc(2, "b@x", true, 5.0, 5.0)], &order)
    };
    let oldest = 210_000;
    assert_eq!(to(&|_| {}), Some(1));
    assert_eq!(to(&|a| a["usageAt"] = json!(T0 - oldest)), Some(1));
    assert_eq!(to(&|a| a["usageAt"] = json!(T0 - oldest - 1)), None);
    assert_eq!(to(&|a| a["usageAt"] = json!(T0 + AHEAD_MS + 1)), None);
    assert_eq!(to(&|a| a["usageAt"] = Value::Null), None);
    for status in ["stale", "error", "relogin", "expired", "http-403"] {
        assert_eq!(to(&|a| a["usageStatus"] = json!(status)), None, "{status}");
    }
    for window in ["fiveHour", "sevenDay"] {
        let full = |a: &mut Value| a["usage"][window]["pct"] = json!(LIMIT_PCT);
        assert_eq!(to(&full), None, "{window}");
        let gone = |a: &mut Value| a["usage"][window] = Value::Null;
        assert_eq!(to(&gone), None, "{window}");
    }
    // Only last known figures: not from now.
    let last = |a: &mut Value| {
        a["lastGoodUsage"] = a["usage"].take();
    };
    assert_eq!(to(&last), None);
}

#[test]
fn at_the_limit_it_takes_the_next_account_not_known_to_be_full() {
    let mut broken = acc(4, "d@x", false, 0.0, 0.0);
    broken["usageStatus"] = json!("relogin");
    let mut unknown = acc(3, "c@x", false, 0.0, 0.0);
    unknown["usage"] = Value::Null;
    unknown["usageStatus"] = json!("error");
    let l = vec![
        acc(1, "a@x", true, 10.0, 100.0),
        acc(2, "b@x", false, 0.0, 0.0),
        unknown,
        broken,
    ];
    let to = |order: &[&str], excluded: &[&str]| {
        let s = Settings {
            enabled: true,
            order: order.iter().map(|e| e.to_string()).collect(),
            excluded: excluded.iter().map(|e| e.to_string()).collect(),
        };
        target(l.clone(), &s)
    };
    assert_eq!(to(&[], &[]), Some(2));
    assert_eq!(to(&["d@x", "c@x", "b@x"], &[]), Some(3));
    assert_eq!(to(&["c@x", "b@x"], &["c@x"]), Some(2));
    assert_eq!(to(&[], &["b@x", "c@x"]), None);
}

#[test]
fn the_active_account_is_checked_within_30_s() {
    assert_eq!(crate::usage_ttl(true), std::time::Duration::from_secs(30));
    assert!(crate::usage_ttl(false) >= crate::usage_ttl(true));
}

#[test]
fn settings_round_trip_and_normalize() {
    let dir = std::env::temp_dir().join(format!(
        "deck-autoswitch-set-{}-{}",
        std::process::id(),
        crate::now_ms()
    ));
    let path = dir.join("auto-switch.json");
    assert_eq!(load(&path), Ok((Settings::default(), false)));
    let s = Settings {
        enabled: false,
        order: vec![" B@X ".into(), "b@x".into(), "a@x".into()],
        excluded: vec!["".into()],
    };
    save(&path, &s.normalized()).unwrap();
    let (back, exists) = load(&path).unwrap();
    assert!(exists);
    assert_eq!(
        back,
        Settings {
            enabled: false,
            order: vec!["b@x".into(), "a@x".into()],
            excluded: vec![]
        }
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn every_account_is_confirmed_and_what_is_not_known_is_not_used_up() {
    let w = World::new();
    w.full("a", T0 + HOUR);
    w.plan("b", |p| p.fails = Some((500, None)));
    w.settings(|s| s.enabled = false);
    w.limit("c", None);
    let shown = || crate::provider_accounts::claude(&w.accounts, &w.auto, w.now()).unwrap();
    let all = shown();
    assert_eq!(all.len(), 3);
    for a in &all {
        assert_eq!(a.billing, crate::provider_accounts::Billing::Confirmed);
        assert!(a.id.starts_with("claude:") && a.id.len() > 7 && !a.id.contains('@'));
    }
    let full = Limit::UsedUp {
        until_ms: Some(T0 + HOUR + 1000),
    };
    assert_eq!(all[0].limit, full);
    assert_eq!(all[1].limit, Limit::NotKnown);
    // Its figures show room, but a session was refused, till when is not said.
    assert_eq!(all[2].limit, Limit::UsedUp { until_ms: None });
    // The reset has come: asked anew, there is room.
    w.sleep(HOUR + 2 * MIN);
    assert_eq!(shown()[0].limit, Limit::HasRoom);
}
